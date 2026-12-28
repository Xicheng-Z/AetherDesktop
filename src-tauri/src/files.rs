//! Local name index. Directory enumeration is parallel and results are published
//! per directory. Only names and directory metadata are cached on this PC.
#[path = "file_cache.rs"]
mod cache;
use crate::file_changes;
use crate::{
    Engine, Res,
    actions::{self, Action},
    native, shell,
    wall_library::local,
};
use serde::{Deserialize, Serialize};
use std::{
    cmp::Reverse,
    collections::{BinaryHeap, HashMap, HashSet, VecDeque},
    os::windows::fs::MetadataExt,
    path::{Path, PathBuf},
    sync::{
        Arc, Condvar, Mutex, RwLock,
        atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering::*},
    },
    thread,
    time::{Duration, Instant},
};
use tauri::{AppHandle, Manager};
use windows::{
    Win32::{
        Storage::FileSystem::{GetDriveTypeW, GetLogicalDrives},
        System::Com::CoTaskMemFree,
        UI::Shell::{ILCreateFromPathW, SHOpenFolderAndSelectItems},
    },
    core::HSTRING,
};
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Options {
    disabled: bool,
    extra: Vec<PathBuf>,
    folders_only: bool,
}
#[derive(Serialize)]
pub struct Report {
    count: usize,
    scanning: bool,
    version: u64,
    skipped: usize,
    options: Options,
    roots: Vec<PathBuf>,
    drives: Vec<String>,
    elapsed_ms: u64,
    dirs: usize,
    partial_watch: bool,
    reused: bool,
    cache_bytes: usize,
    repaired: usize,
    fallback: bool,
    cache_error: bool,
}
const SHARDS: usize = 8;
static SEQUENCE: AtomicU64 = AtomicU64::new(1);
fn seq() -> u64 {
    SEQUENCE.fetch_add(1, Relaxed)
}
// One allocation per directory, instead of strings and token arrays per file.
// NUL separates records; Windows disallows tabs and newlines in ordinary names.
struct Rows {
    data: Box<str>,
    count: usize,
    serial: u64,
    stamp: file_changes::Stamp,
}
impl Rows {
    fn list(&self) -> impl Iterator<Item = (bool, &str, &str)> {
        listings(&self.data)
    }
}
fn listings(packed: &str) -> impl Iterator<Item = (bool, &str, &str)> {
    packed.split_terminator('\0').filter_map(|line| {
        let (flag, t) = line.split_at_checked(1)?;
        let (name, keys) = t.split_once('\t').unwrap_or((t, t));
        if name.is_empty() || name == "." || name == ".." || name.contains(['\\', '/', ':']) {
            return None;
        }
        Some((flag == "d", name, keys))
    })
}
fn append(data: &mut String, name: &str, dir: bool) {
    data.push(if dir { 'd' } else { 'f' });
    data.push_str(name);
    if name.is_ascii() {
        if name
            .bytes()
            .any(|c| c.is_ascii_uppercase() || c.is_ascii_whitespace() || c == b'\'')
        {
            data.push('\t');
            data.extend(
                name.bytes()
                    .filter(|c| !c.is_ascii_whitespace() && *c != b'\'')
                    .map(|c| char::from(c.to_ascii_lowercase())),
            );
        }
    } else {
        let keys = actions::tokens(name);
        if keys.len() != 1 || keys[0] != name {
            data.push('\t');
            for (i, k) in keys.iter().enumerate() {
                if i != 0 {
                    data.push('\n')
                }
                data.push_str(k)
            }
        }
    }
    data.push('\0')
}
#[derive(Default)]
pub struct Index {
    catalog: RwLock<Arc<Catalog>>,
    last: Mutex<Option<Instant>>,
}
#[derive(Default)]
pub(crate) struct Catalog {
    base: RwLock<Option<Arc<cache::Base>>>,
    reused: AtomicBool,
    repaired: AtomicUsize,
    fallback: AtomicBool,
    cache_error: AtomicBool,
    shards: [RwLock<HashMap<PathBuf, Rows>>; SHARDS],
    count: AtomicUsize,
    dirs: AtomicUsize,
    skipped: AtomicUsize,
    version: AtomicU64,
    busy: AtomicBool,
    pub(crate) stop: AtomicBool,
    pub(crate) overflow: AtomicBool,
    roots: Vec<PathBuf>,
    drives: Vec<String>,
    data: PathBuf,
    started: Option<Instant>,
    elapsed: AtomicU64,
    dirty: Mutex<HashSet<PathBuf>>,
    wake: Condvar,
    results: Mutex<VecDeque<(String, PathBuf, bool, u64)>>,
}
fn fixed() -> Vec<String> {
    let mask = unsafe { GetLogicalDrives() };
    (0..26)
        .filter(|i| mask & (1 << i) != 0)
        .map(|i| format!("{}:\\", char::from(b'A' + i)))
        .filter(|s| unsafe { GetDriveTypeW(&HSTRING::from(s)) == 3 })
        .collect()
}
fn roots(data: &Path, options: &Options) -> (Vec<PathBuf>, Vec<String>) {
    if native::isolated() {
        return (vec![data.join("SearchFixtures")], vec![]);
    }
    let mut dirs = options.extra.clone();
    dirs.extend(shell::personal_folders());
    let drives = if options.folders_only {
        vec![]
    } else {
        fixed()
    };
    dirs.extend(drives.iter().map(PathBuf::from));
    let mut seen = HashSet::new();
    dirs.retain(|p| seen.insert(p.to_string_lossy().to_lowercase()));
    (dirs, drives)
}
fn hidden(name: &str, meta: &std::fs::Metadata) -> bool {
    meta.file_attributes() & 0x400 != 0
        || name.eq_ignore_ascii_case("$Recycle.Bin")
        || name.eq_ignore_ascii_case("System Volume Information")
        || name.starts_with("~$")
        || name.contains(['\0', '\n', '\t', '\r'])
}
fn same(a: &Path, b: &Path) -> bool {
    a.as_os_str().eq_ignore_ascii_case(b.as_os_str())
}
fn read_dir(path: &Path, data: &Path, stop: &AtomicBool) -> Option<(Rows, Vec<PathBuf>)> {
    let mut packed = String::new();
    let mut children = Vec::new();
    let mut count = 0usize;
    // Windows supplies attributes in the directory enumeration record. Skip
    // every reparse point before enqueueing it. Recheck links on open.
    if same(path, data) {
        return None;
    }
    #[cfg(test)]
    if std::env::var_os("AETHER_QA_EXCLUDE").is_some_and(|p| same(Path::new(&p), path)) {
        return None;
    }
    let stamp = file_changes::stamp(path)?;
    for entry in path.read_dir().ok()?.flatten() {
        if count.is_multiple_of(256) && stop.load(Relaxed) {
            return None;
        }
        let Ok(meta) = entry.metadata() else { continue };
        let Ok(name) = entry.file_name().into_string() else {
            continue;
        };
        if hidden(&name, &meta) {
            continue;
        }
        if meta.is_dir() {
            let child = path.join(&name);
            if same(&child, data) {
                continue;
            }
            children.push(child)
        }
        append(&mut packed, &name, meta.is_dir());
        count += 1;
    }
    Some((
        Rows {
            data: packed.into_boxed_str(),
            count,
            serial: seq(),
            stamp,
        },
        children,
    ))
}
fn shard(p: &Path) -> usize {
    use std::hash::{DefaultHasher, Hash, Hasher};
    let mut h = DefaultHasher::new();
    p.hash(&mut h);
    h.finish() as usize % SHARDS
}
impl Catalog {
    fn new(roots: Vec<PathBuf>, drives: Vec<String>, data: PathBuf) -> Self {
        Self {
            roots,
            drives,
            data,
            busy: AtomicBool::new(true),
            started: Some(Instant::now()),
            version: AtomicU64::new(seq()),
            ..Self::default()
        }
    }
    fn elapsed_ms(&self) -> u64 {
        if self.busy.load(Acquire) {
            self.started.map_or(0, |t| t.elapsed().as_millis() as u64)
        } else {
            self.elapsed.load(Relaxed)
        }
    }
    fn contains(&self, path: &Path) -> bool {
        self.base
            .read()
            .unwrap()
            .as_ref()
            .is_some_and(|b| b.contains(path))
            || self.shards[shard(path)].read().unwrap().contains_key(path)
    }
    fn publish(&self, path: PathBuf, rows: Rows) -> Option<Rows> {
        let n = rows.count;
        let cached = self
            .base
            .read()
            .unwrap()
            .as_ref()
            .and_then(|b| b.row(&path, true));
        let old = self.shards[shard(&path)]
            .write()
            .unwrap()
            .insert(path, rows)
            .or(cached);
        self.count.fetch_add(n, Relaxed);
        if let Some(prev) = &old {
            self.count.fetch_sub(prev.count, Relaxed);
        } else {
            self.dirs.fetch_add(1, Relaxed);
        }
        self.version.fetch_add(1, Release);
        old
    }
    fn remove_tree(&self, root: PathBuf) {
        let mut queue = vec![root];
        while let Some(p) = queue.pop() {
            let cached = self
                .base
                .read()
                .unwrap()
                .as_ref()
                .and_then(|b| b.row(&p, true));
            let old = self.shards[shard(&p)]
                .write()
                .unwrap()
                .remove(&p)
                .or(cached);
            if let Some(old) = old {
                self.count.fetch_sub(old.count, Relaxed);
                self.dirs.fetch_sub(1, Relaxed);
                for (dir, name, _) in old.list() {
                    if dir {
                        queue.push(p.join(name))
                    }
                }
                self.version.fetch_add(1, Release);
            }
        }
    }
    pub(crate) fn changed(&self, paths: Vec<PathBuf>) {
        let mut pending = self.dirty.lock().unwrap();
        for p in paths {
            if !native::isolated() && p.starts_with(&self.data) {
                continue;
            }
            if pending.len() >= 32768 {
                self.overflow.store(true, Release);
                break;
            }
            pending.insert(p);
        }
        if !pending.is_empty() {
            self.wake.notify_one();
        }
    }
    fn revise(&self, path: PathBuf) {
        if !self.contains(&path) && !self.roots.iter().any(|r| same(r, &path)) {
            return;
        }
        if !local(&path).is_some_and(|m| m.is_dir()) {
            self.remove_tree(path);
            return;
        }
        let Some((rows, children)) = read_dir(&path, &self.data, &self.stop) else {
            return;
        };
        let old = self.publish(path.clone(), rows);
        if let Some(old) = old {
            let names = children.iter().map(|p| p.as_path()).collect::<HashSet<_>>();
            for (dir, name, _) in old.list() {
                if dir {
                    let child = path.join(name);
                    if !names.contains(child.as_path()) {
                        self.remove_tree(child);
                    }
                }
            }
        }
        let mut queue = children;
        while let Some(child) = queue.pop() {
            if self.stop.load(Acquire) {
                break;
            }
            if self.contains(&child) {
                continue;
            }
            if let Some((rows, more)) = read_dir(&child, &self.data, &self.stop) {
                self.publish(child, rows);
                queue.extend(more)
            }
        }
    }
    fn compact(&self, volumes: &[file_changes::Volume]) {
        if let Some(base) = cache::store(self, volumes) {
            let mut gate = self.base.write().unwrap();
            for shard in &self.shards {
                *shard.write().unwrap() = HashMap::new();
            }
            *gate = Some(base);
            self.cache_error.store(false, Release);
        } else {
            self.cache_error.store(true, Release);
        }
    }
    fn initialize(&self, workers: usize, force: bool) {
        let checkpoints = file_changes::checkpoints(&self.roots);
        if !force
            && let Some(now) = checkpoints.as_ref()
            && let Some(snapshot) =
                cache::Base::open(&cache::location(&self.data), &self.roots, now)
        {
            let base = Arc::new(snapshot);
            self.count.store(base.count, Relaxed);
            self.dirs.store(base.len(), Relaxed);
            self.skipped.store(base.skipped, Relaxed);
            *self.base.write().unwrap() = Some(base.clone());
            self.reused.store(true, Release);
            self.version.fetch_add(1, Release);
            if let Some(fallback) = base.reconcile(self, now) {
                if fallback || self.repaired.load(Relaxed) > 4096 {
                    self.compact(now)
                }
                self.elapsed.store(self.elapsed_ms(), Relaxed);
                self.version.fetch_add(1, Release);
                self.busy.store(false, Release);
                return;
            }
            if self.stop.load(Acquire) {
                return;
            }
            self.overflow.store(true, Release);
            self.busy.store(false, Release);
            return;
        }
        self.enumerate(workers);
        if !self.stop.load(Acquire) {
            if let Some(now) = checkpoints {
                self.compact(&now)
            } else {
                self.cache_error.store(true, Release)
            }
        }
        self.elapsed.store(self.elapsed_ms(), Relaxed);
        self.version.fetch_add(1, Release);
        self.busy.store(false, Release);
    }
    fn monitor(&self) {
        let mut next_checkpoint = Instant::now() + Duration::from_secs(300);
        while !self.stop.load(Acquire) {
            let mut pending = self.dirty.lock().unwrap();
            while pending.is_empty() && !self.stop.load(Acquire) {
                pending = self.wake.wait(pending).unwrap();
            }
            drop(pending);
            if self.stop.load(Acquire) {
                break;
            }
            thread::sleep(Duration::from_millis(240));
            let batch = std::mem::take(&mut *self.dirty.lock().unwrap());
            for dir in batch {
                if self.stop.load(Acquire) {
                    return;
                }
                self.revise(dir);
            }
            if Instant::now() >= next_checkpoint && !self.overflow.load(Acquire) {
                // Bound the live overlay. Retain conservative journal cursors
                // so racing changes are rechecked after a process exit.
                let edits: usize = self.shards.iter().map(|s| s.read().unwrap().len()).sum();
                if edits >= 8192 {
                    let checkpoints = self.base.read().unwrap().as_ref().map(|b| b.checkpoints());
                    if let Some(old) = checkpoints {
                        self.compact(&old);
                    }
                }
                next_checkpoint = Instant::now() + Duration::from_secs(300);
            }
        }
    }
    fn cancel(&self) {
        let _pending = self.dirty.lock().unwrap();
        self.stop.store(true, Release);
        self.wake.notify_all();
    }
    fn listen(self: &Arc<Self>) {
        for root in &self.roots {
            if self.roots.iter().any(|r| r != root && root.starts_with(r)) {
                continue;
            }
            if local(root).is_some_and(|m| m.is_dir()) {
                crate::file_watch::start(root.clone(), Arc::downgrade(self))
            }
        }
    }
    fn enumerate(&self, workers: usize) {
        let mut ready = VecDeque::new();
        for p in &self.roots {
            if local(p).is_some_and(|m| m.is_dir()) {
                ready.push_back(p.clone())
            } else {
                self.skipped.fetch_add(1, Relaxed);
            }
        }
        let remaining = ready.len();
        let queue = Mutex::new((ready, remaining));
        let signal = Condvar::new();
        thread::scope(|scope| {
            for _ in 0..workers {
                scope.spawn(|| {
                    loop {
                        let path = {
                            let mut q = queue.lock().unwrap();
                            loop {
                                if self.stop.load(Acquire) || q.1 == 0 {
                                    return;
                                }
                                if let Some(p) = q.0.pop_front() {
                                    break p;
                                }
                                q = signal.wait(q).unwrap();
                            }
                        };
                        let rows = read_dir(&path, &self.data, &self.stop);
                        let mut more = Vec::new();
                        if let Some((rows, children)) = rows {
                            self.publish(path, rows);
                            more = children;
                            if self.roots.len() > 1 {
                                more.retain(|p| !self.roots.iter().any(|r| same(p, r)));
                            }
                        } else {
                            self.skipped.fetch_add(1, Relaxed);
                        }
                        let mut q = queue.lock().unwrap();
                        q.1 = q.1 - 1 + more.len();
                        q.0.extend(more);
                        if q.1 == 0 || self.stop.load(Acquire) {
                            signal.notify_all()
                        } else if !q.0.is_empty() {
                            signal.notify_one()
                        }
                    }
                });
            }
        });
    }
    #[cfg(test)]
    fn scan(&self, workers: usize) {
        self.enumerate(workers);
        self.elapsed.store(self.elapsed_ms(), Relaxed);
        self.version.fetch_add(1, Release);
        self.busy.store(false, Release)
    }
}
fn score(key: &str, q: &str) -> Option<i32> {
    let index = key.find(q)?;
    let stem = key.rsplit_once('.').map(|p| p.0);
    Some(if key == q {
        1820
    } else if stem == Some(q) {
        1730
    } else if index == 0 {
        1120 - key.len().min(110) as i32
    } else {
        780 - index.min(190) as i32
    })
}
fn can_open(p: &Path) -> bool {
    let ext = p
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    matches!(
        ext.as_str(),
        "txt"
            | "md"
            | "pdf"
            | "rtf"
            | "doc"
            | "docx"
            | "xls"
            | "xlsx"
            | "ppt"
            | "pptx"
            | "csv"
            | "odt"
            | "ods"
            | "odp"
            | "epub"
            | "png"
            | "jpg"
            | "jpeg"
            | "webp"
            | "gif"
            | "bmp"
            | "heic"
            | "tif"
            | "tiff"
            | "mp3"
            | "mp4"
            | "m4a"
            | "wav"
            | "mov"
            | "flac"
            | "avi"
            | "webm"
            | "mkv"
            | "zip"
            | "7z"
            | "rar"
            | "json"
            | "log"
            | "pyi"
            | "rs"
            | "cpp"
            | "h"
            | "css"
            | "tsv"
    )
}

type Hit = (i32, u64, usize, PathBuf, bool);
impl Catalog {
    fn matches(
        &self,
        range: std::ops::Range<usize>,
        mapped: Option<(&cache::Base, &cache::View)>,
        prefix: &str,
        file: &str,
        terms: &[String],
    ) -> Vec<Hit> {
        let finder = memchr::memmem::Finder::new(file.as_bytes());
        let mut out = Vec::new();
        for s in range {
            let lock = self.shards[s].read().unwrap();
            let mut top = BinaryHeap::new();
            let cold = mapped.into_iter().flat_map(|(base, view)| {
                let first = base.len() * s / SHARDS;
                let last = base.len() * (s + 1) / SHARDS;
                (first..last)
                    .filter_map(move |i| base.at(view, i))
                    .map(|r| (r.path, r.data, r.serial))
            });
            let hot = lock
                .iter()
                .map(|(path, rows)| (path.as_path(), rows.data.as_ref(), rows.serial));
            for (path, data, serial) in hot.chain(cold) {
                if data.is_empty() || (terms.len() < 2 && finder.find(data.as_bytes()).is_none()) {
                    continue;
                }
                if terms.len() > 1 && !terms.iter().any(|k| data.contains(k)) {
                    continue;
                }
                let folder = if !prefix.is_empty() || terms.len() > 1 {
                    actions::norm(&path.to_string_lossy())
                } else {
                    String::new()
                };
                if !prefix.is_empty() && !folder.contains(prefix) {
                    continue;
                }
                for (i, (dir, name, keys)) in listings(data).enumerate() {
                    let mut rank = keys.split('\n').filter_map(|k| score(k, file)).max();
                    if rank.is_none()
                        && terms.len() > 1
                        && terms.iter().all(|k| keys.contains(k) || folder.contains(k))
                        && terms.iter().any(|k| keys.contains(k))
                    {
                        rank = Some(660)
                    }
                    if let Some(mut rank) = rank {
                        if !prefix.is_empty() && prefix == folder {
                            rank += 100
                        }
                        let key = (Reverse(rank), serial, i, path, name, dir);
                        if top.len() < 128 {
                            top.push(key)
                        } else if top.peek().is_some_and(|old| *old > key) {
                            *top.peek_mut().unwrap() = key
                        }
                    }
                }
            }
            out.extend(
                top.into_iter()
                    .map(|(Reverse(rank), serial, i, p, name, dir)| {
                        (rank, serial, i, p.join(name), dir)
                    }),
            );
        }
        out
    }
    fn find(&self, query: &str) -> Vec<(i32, Action)> {
        let normalized = actions::norm(query.trim().trim_matches('"')).replace('/', "\\");
        let q = normalized.trim_start_matches('*');
        if q.is_empty() || q.len() > 768 || self.stop.load(Acquire) {
            return vec![];
        }
        let (prefix, file) = q.rsplit_once('\\').unwrap_or(("", q));
        let terms = query
            .split_whitespace()
            .map(actions::norm)
            .collect::<Vec<_>>();
        let base = self.base.read().unwrap();
        let view = base.as_ref().and_then(|b| b.view());
        let mapped = base.as_deref().zip(view.as_ref());
        let mut hits = if self.count.load(Relaxed) < 60000 {
            self.matches(0..SHARDS, mapped, prefix, file, &terms)
        } else {
            thread::scope(|s| {
                let handles = (0..SHARDS)
                    .step_by(2)
                    .map(|i| {
                        let terms = &terms;
                        s.spawn(move || self.matches(i..i + 2, mapped, prefix, file, terms))
                    })
                    .collect::<Vec<_>>();
                handles
                    .into_iter()
                    .flat_map(|h| h.join().unwrap_or_default())
                    .collect::<Vec<_>>()
            })
        };
        drop(view);
        drop(base);
        hits.sort_unstable_by_key(|v| (Reverse(v.0), v.1, v.2));
        let mut out = vec![];
        let mut recent = Vec::new();
        for (rank, serial, i, p, dir) in hits {
            let Some(m) = local(&p) else { continue };
            let Some(name) = p.file_name().and_then(|s| s.to_str()) else {
                continue;
            };
            if m.is_dir() != dir || hidden(name, &m) {
                continue;
            }
            let kind = if dir {
                "folder"
            } else if can_open(&p) {
                "file"
            } else {
                "locate"
            };
            let id = format!("item:{serial}:{i}");
            out.push((
                rank,
                Action {
                    id: id.clone(),
                    label: name.into(),
                    kind,
                    path: p.to_string_lossy().into(),
                    sub: p.parent().unwrap_or(Path::new("")).to_string_lossy().into(),
                    tokens: vec![],
                    target: String::new(),
                },
            ));
            recent.push((id, p, dir, serial));
            if out.len() >= 64 {
                break;
            }
        }
        let mut cache = self.results.lock().unwrap();
        cache.extend(recent);
        while cache.len() > 2048 {
            cache.pop_front();
        }
        out
    }
    fn resolve(&self, id: &str) -> Res<(PathBuf, bool)> {
        let (_, p, dir, version) = self
            .results
            .lock()
            .unwrap()
            .iter()
            .rev()
            .find(|r| r.0 == id)
            .cloned()
            .ok_or("索引已变化，请重新搜索")?;
        let parent = p.parent().ok_or("无效的路径")?;
        let serial = self.shards[shard(parent)]
            .read()
            .unwrap()
            .get(parent)
            .map(|r| r.serial)
            .or_else(|| {
                self.base
                    .read()
                    .unwrap()
                    .as_ref()
                    .and_then(|b| b.row(parent, false))
                    .map(|r| r.serial)
            });
        if self.stop.load(Acquire) || serial != Some(version) {
            return Err("目录已变化，请重新搜索".into());
        }
        let m = local(&p).ok_or("文件已被移动或删除")?;
        if m.is_dir() != dir
            || hidden(
                p.file_name().and_then(|s| s.to_str()).ok_or("路径无效")?,
                &m,
            )
        {
            return Err("文件状态已改变".into());
        }
        Ok((p, dir))
    }
}
pub fn start(a: &AppHandle, force: bool) {
    let st = a.state::<Engine>();
    let idx = &st.files;
    let (options, data) = {
        let db = st.store.lock().unwrap();
        (db.file_options().unwrap_or_default(), db.dir.clone())
    };
    let enabled = !options.disabled && crate::settings_for(a).launcher && !st.paused.load(Acquire);
    let mut current = idx.catalog.write().unwrap();
    if !force && current.started.is_some() && !current.stop.load(Acquire) {
        return;
    }
    current.cancel();
    if !enabled {
        if options.disabled {
            cache::forget(&data);
        }
        *current = Arc::default();
        return;
    }
    let ticket = seq();
    let pending = Catalog {
        started: Some(Instant::now()),
        ..Default::default()
    };
    pending.version.store(ticket, Relaxed);
    pending.busy.store(true, Release);
    *current = Arc::new(pending);
    let app = a.clone();
    thread::spawn(move || {
        let (paths, drives) = roots(&data, &options);
        let catalog = Arc::new(Catalog::new(paths, drives, data));
        let state = app.state::<Engine>();
        {
            let mut current = state.files.catalog.write().unwrap();
            if current.version.load(Acquire) != ticket || current.stop.load(Acquire) {
                return;
            }
            *current = catalog.clone();
            *state.files.last.lock().unwrap() = Some(Instant::now());
        }
        catalog.listen();
        let n = thread::available_parallelism()
            .map_or(4, usize::from)
            .clamp(2, 8);
        catalog.initialize(n, force);
        if catalog.reused.load(Acquire) {
            crate::metric(&app, "index_reused", 1.);
        }
        crate::metric(
            &app,
            "index_repaired",
            catalog.repaired.load(Relaxed) as f64,
        );
        if catalog.stop.load(Acquire) {
            return;
        }
        crate::metric(&app, "file_count", catalog.count.load(Relaxed) as f64);
        crate::metric(&app, "file_scan_ms", catalog.elapsed_ms() as f64);
        drop(app);
        catalog.monitor()
    });
}
pub fn find(a: &AppHandle, query: &str) -> Vec<(i32, Action)> {
    let index = a.state::<Engine>().files.catalog.read().unwrap().clone();
    index.find(query)
}
#[tauri::command]
pub fn file_status(app: AppHandle) -> Res<Report> {
    let st = app.state::<Engine>();
    let options = st.store.lock().unwrap().file_options()?;
    let idx = &st.files;
    let catalog = idx.catalog.read().unwrap().clone();
    let refresh = {
        let mut last = idx.last.lock().unwrap();
        if last.is_some_and(|v| v.elapsed() > Duration::from_secs(10))
            && !catalog.busy.load(Acquire)
        {
            *last = Some(Instant::now());
            !options.disabled
                && !options.folders_only
                && !native::isolated()
                && catalog.drives != fixed()
        } else {
            false
        }
    };
    if refresh {
        start(&app, true)
    }
    Ok(Report {
        options,
        count: catalog.count.load(Relaxed),
        dirs: catalog.dirs.load(Relaxed),
        version: catalog.version.load(Acquire),
        skipped: catalog.skipped.load(Relaxed),
        roots: catalog.roots.clone(),
        drives: catalog.drives.clone(),
        scanning: catalog.busy.load(Acquire),
        elapsed_ms: catalog.elapsed_ms(),
        partial_watch: catalog.overflow.load(Acquire),
        cache_bytes: catalog
            .base
            .read()
            .unwrap()
            .as_ref()
            .map_or(0, |b| b.bytes()),
        reused: catalog.reused.load(Acquire),
        repaired: catalog.repaired.load(Acquire),
        fallback: catalog.fallback.load(Acquire),
        cache_error: catalog.cache_error.load(Acquire),
    })
}
#[tauri::command]
pub async fn file_scope(app: AppHandle, action: String, path: Option<PathBuf>) -> Res<()> {
    let added = if action == "add" {
        if native::isolated() {
            return Err("隔离测试不能添加外部文件夹".into());
        }
        let owner = crate::ui::hwnd(&app, "main").ok_or("主窗口不可用")?.0 as isize;
        let folder = tauri::async_runtime::spawn_blocking(move || {
            shell::dialog(native::handle(owner), shell::Selection::Folder)
                .map_err(|e| e.to_string())
        })
        .await
        .map_err(|e| e.to_string())??;
        let Some(folder) = folder else { return Ok(()) };
        if !local(&folder).is_some_and(|m| m.is_dir()) {
            return Err("请选择本地文件夹，暂不支持网络路径或链接".into());
        }
        Some(folder)
    } else {
        None
    };
    let st = app.state::<Engine>();
    {
        let db = st.store.lock().unwrap();
        let mut opt = db.file_options()?;
        match action.as_str() {
            "add" => {
                let folder = added.ok_or("缺少目录")?;
                if opt.extra.len() >= 16 {
                    return Err("最多添加 16 个目录".into());
                }
                if opt
                    .extra
                    .iter()
                    .any(|v| v.as_os_str().eq_ignore_ascii_case(folder.as_os_str()))
                {
                    return Err("已添加该目录".into());
                }
                opt.extra.push(folder);
                opt.disabled = false;
            }
            "remove" => opt.extra.retain(|v| Some(v) != path.as_ref()),
            "refresh" => {
                drop(db);
                start(&app, true);
                return Ok(());
            }
            "all" => opt.folders_only = false,
            "personal" => opt.folders_only = true,
            "disable" => opt.disabled = true,
            "enable" => opt.disabled = false,
            _ => return Err("未知索引操作".into()),
        }
        db.save_file_options(&opt)?;
    }
    start(&app, true);
    Ok(())
}
#[tauri::command]
pub async fn open_item(app: AppHandle, id: String, reveal: bool) -> Res<()> {
    let st = app.state::<Engine>();
    if st.paused.load(Acquire)
        || !crate::settings_for(&app).launcher
        || st.store.lock().unwrap().file_options()?.disabled
    {
        return Err("文件搜索已暂停".into());
    }
    let catalog = st.files.catalog.read().unwrap().clone();
    let seq = st.panel.lock().unwrap().route.seq;
    tauri::async_runtime::spawn_blocking(move || {
        let (p, dir) = catalog.resolve(&id)?;
        if native::isolated() {
            return Err("隔离测试不打开外部文件".to_string());
        }
        shell::in_sta(|| {
            if reveal || (!dir && !can_open(&p)) {
                unsafe {
                    let item = ILCreateFromPathW(&HSTRING::from(p.as_os_str()));
                    if item.is_null() {
                        return Err("无法定位文件".into());
                    }
                    let result = SHOpenFolderAndSelectItems(item, None, 0);
                    CoTaskMemFree(Some(item.cast()));
                    result.map_err(|_| "无法打开所在文件夹".to_string())
                }
            } else if dir {
                native::open_folder(&p)
            } else {
                native::launch(p.to_str().ok_or("路径无效")?)
            }
        })
    })
    .await
    .map_err(|e| e.to_string())??;
    if st.panel.lock().unwrap().route.seq == seq {
        crate::ui::hide(&app)
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn walk(roots: Vec<PathBuf>, data: &Path, _: impl Fn() -> bool) -> Catalog {
        let catalog = Catalog::new(roots, vec![], data.to_owned());
        catalog.scan(3);
        catalog
    }
    fn fixture(case: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "aether-file-{case}-{}-{}",
            std::process::id(),
            crate::store::now()
        ));
        std::fs::create_dir(&dir).unwrap();
        dir
    }
    #[test]
    fn names_extensions_pinyin_and_folders() {
        let dir = fixture("names");
        let nested = dir.join("课程");
        std::fs::create_dir(&nested).unwrap();
        std::fs::write(nested.join("高等数学期末报告.PDF"), b"private body").unwrap();
        std::fs::write(dir.join("高等数学期末报告.PDF"), b"").unwrap();
        std::fs::write(dir.join("高等数学期末报告-副本.PDF"), b"").unwrap();
        std::fs::write(dir.join("Plan 2026.txt"), b"").unwrap();
        let c = walk(vec![dir.clone(), nested.clone()], Path::new(""), || false);
        assert_eq!(c.count.load(Relaxed), 5);
        assert_eq!(c.find("*.pdf").len(), 3);
        assert_eq!(c.find("课程").first().unwrap().1.kind, "folder");
        for q in ["高等数学", "gdsx", "gaodengshuxue", "高等 报告", "报告"] {
            assert_eq!(c.find(q).len(), 3, "{q}");
        }
        assert_eq!(c.find("课程 期末").len(), 1);
        assert_eq!(c.find("课程\\期末").len(), 1);
        assert_eq!(
            c.find("高等数学期末报告")[0].1.label,
            "高等数学期末报告.PDF"
        );
        assert_eq!(c.find("PLAN2026")[0].1.kind, "file");
        assert!(c.find("private body").is_empty() && c.find("").is_empty());
        std::fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn closed_registry_excludes_private_data_and_executables_never_run() {
        let dir = fixture("ids");
        let secret = dir.join("data");
        std::fs::create_dir(&secret).unwrap();
        std::fs::write(secret.join("secret.xlsx"), b"").unwrap();
        std::fs::write(dir.join("~$draft.docx"), b"").unwrap();
        let file = dir.join("run.cmd");
        std::fs::write(&file, b"").unwrap();
        let c = walk(vec![dir.clone()], &secret, || false);
        assert_eq!(c.count.load(Relaxed), 1);
        let (_, hit) = c.find("run").pop().unwrap();
        assert_eq!(hit.kind, "locate");
        assert!(c.resolve("C:\\bogus.exe").is_err());
        assert_eq!(c.resolve(&hit.id).unwrap().0, file);
        c.revise(dir.clone());
        assert!(c.resolve(&hit.id).is_err());
        std::fs::remove_file(file).unwrap();
        assert!(c.find("run").is_empty());
        std::fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn capped_results_still_rank_exact_names_first() {
        let dir = fixture("rank");
        for i in 0..145 {
            std::fs::write(dir.join(format!("plan-{i}.pdf")), b"").unwrap();
        }
        std::fs::write(dir.join("plan.pdf"), b"").unwrap();
        let c = walk(vec![dir.clone()], Path::new(""), || false);
        let matches = c.find("plan");
        assert_eq!(matches.len(), 64);
        assert_eq!(matches[0].1.label, "plan.pdf");
        let all = actions::combine(actions::catalog(vec![]), matches, "plan");
        assert_eq!(all[0].label, "plan.pdf");
        std::fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    #[ignore = "aggregate only, check Windows known folder availability without enumerating contents"]
    fn check_default_folders() {
        let roots = shell::personal_folders();
        let accessible = roots
            .iter()
            .filter(|r| local(r).is_some_and(|m| m.is_dir()))
            .count();
        println!("known folders={} accessible={}", roots.len(), accessible);
        assert!(!roots.is_empty() && accessible > 0);
    }

    #[test]
    fn revision_and_subtree() {
        let root = fixture("refresh");
        let catalog = walk(vec![root.clone()], Path::new(""), || false);
        let sub = root.join("moved");
        std::fs::create_dir(&sub).unwrap();
        std::fs::write(sub.join("nested.txt"), []).unwrap();
        catalog.revise(root.clone());
        assert_eq!(catalog.find("nested").len(), 1);
        std::fs::remove_dir_all(&sub).unwrap();
        catalog.revise(root.clone());
        assert_eq!(catalog.count.load(Relaxed), 0);
        std::fs::remove_dir(root).unwrap();
    }
    #[test]
    #[ignore = "benchmarks isolated synthetic names"]
    fn scan_bench() {
        let path = PathBuf::from(std::env::var_os("AETHER_BENCH_ROOT").unwrap());
        for workers in [1, 4, 8] {
            let mut trials = vec![];
            for _ in 0..5 {
                let c = Catalog::new(vec![path.clone()], vec![], PathBuf::new());
                c.scan(workers);
                assert_eq!(c.count.load(Relaxed), 41000);
                trials.push(c.elapsed_ms());
                assert_eq!(c.find("bgzy").len(), 64);
            }
            trials.sort();
            println!(
                "workers={workers} count=41000 times={trials:?} median={}",
                trials[2]
            );
        }
    }
    #[test]
    #[ignore = "read-only local filename count and timings, no user names or paths logged"]
    fn fixed_drive_bench() {
        assert_eq!(std::env::var("AETHER_COUNT_DRIVES").as_deref(), Ok("1"));
        let exclude = PathBuf::from(std::env::var_os("AETHER_QA_EXCLUDE").unwrap());
        let (roots, drives) = roots(&exclude, &Options::default());
        let c = Catalog::new(roots, drives.clone(), exclude);
        let start = Instant::now();
        thread::scope(|s| {
            s.spawn(|| c.scan(8));
            for _ in 0..180 {
                thread::sleep(Duration::from_secs(1));
                if !c.busy.load(Acquire) {
                    break;
                }
                if start.elapsed().as_secs() <= 3 || start.elapsed().as_secs().is_multiple_of(10) {
                    println!(
                        "seconds={} indexed={} dirs={}",
                        start.elapsed().as_secs(),
                        c.count.load(Relaxed),
                        c.dirs.load(Relaxed)
                    );
                }
            }
        });
        for (i, drive) in drives.iter().enumerate() {
            let count: usize = c
                .shards
                .iter()
                .map(|s| {
                    s.read()
                        .unwrap()
                        .iter()
                        .filter(|(p, _)| p.starts_with(drive))
                        .map(|(_, r)| r.count)
                        .sum::<usize>()
                })
                .sum();
            println!("drive={} entries={count}", i + 1);
        }
        println!(
            "drives={} count={} dirs={} skipped={} ms={}",
            drives.len(),
            c.count.load(Relaxed),
            c.dirs.load(Relaxed),
            c.skipped.load(Relaxed),
            c.elapsed_ms()
        );
        for (i, q) in ["AetherNonexistentQaFile98525", "*.pdf", "2026", "a"]
            .iter()
            .enumerate()
        {
            let start = Instant::now();
            let hits = c.find(q);
            println!(
                "query={} returned={} ms={}",
                i,
                hits.len(),
                start.elapsed().as_millis()
            );
        }
        assert!(c.count.load(Relaxed) > 200000);
    }
}

#[cfg(test)]
mod persistence {
    use super::*;
    fn tree(label: &str) -> (PathBuf, PathBuf) {
        let root = std::env::temp_dir().join(format!(
            "aether-index-{label}-{}-{}",
            std::process::id(),
            seq()
        ));
        let data = root.join("index");
        std::fs::create_dir_all(&data).unwrap();
        (root, data)
    }
    fn make(root: &Path, data: &Path) -> Catalog {
        let c = Catalog::new(vec![root.to_owned()], vec![], data.to_owned());
        c.initialize(3, false);
        c
    }
    #[test]
    fn saved_snapshot_and_offline_edits() {
        let (root, data) = tree("offline");
        let dir = root.join("归档");
        std::fs::create_dir(&dir).unwrap();
        std::fs::write(dir.join("旧资料.pdf"), []).unwrap();
        std::fs::write(dir.join("移除文件.docx"), []).unwrap();
        {
            let c = make(&root, &data);
            assert_eq!(c.count.load(Relaxed), 3);
            assert!(c.base.read().unwrap().is_some());
            assert_eq!(c.find("jzl").len(), 1);
            assert!(c.shards.iter().all(|s| s.read().unwrap().is_empty()));
        }
        std::fs::rename(dir.join("旧资料.pdf"), dir.join("新资料.pdf")).unwrap();
        std::fs::remove_file(dir.join("移除文件.docx")).unwrap();
        std::fs::create_dir(dir.join("added")).unwrap();
        std::fs::write(dir.join("added/created.txt"), []).unwrap();
        let c = make(&root, &data);
        assert!(c.reused.load(Relaxed));
        println!(
            "repaired={} fallback={}",
            c.repaired.load(Relaxed),
            c.fallback.load(Relaxed)
        );
        assert!(c.find("jzl").is_empty());
        assert_eq!(c.find("xzl").len(), 1);
        assert!(c.find("移除文件").is_empty());
        let h = c.find("created").pop().unwrap().1;
        assert!(c.resolve(&h.id).is_ok());
        assert_eq!(c.count.load(Relaxed), 4);
        c.compact(&file_changes::checkpoints(&c.roots).unwrap());
        assert!(!c.cache_error.load(Acquire));
        drop(c);
        let c = make(&root, &data);
        assert_eq!(c.count.load(Relaxed), 4);
        assert_eq!(c.find("created").len(), 1);
        drop(c);
        cache::forget(&data);
        assert!(!cache::location(&data).exists());
        std::fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn damaged_or_changed_scope_is_not_reused() {
        let (root, data) = tree("damage");
        std::fs::write(root.join("private.txt"), b"unindexed body").unwrap();
        drop(make(&root, &data));
        let file = cache::location(&data);
        let mut raw = std::fs::read(&file).unwrap();
        assert!(!raw.windows(14).any(|v| v == b"unindexed body"));
        raw[12] ^= 1;
        std::fs::write(&file, raw).unwrap();
        let c = make(&root, &data);
        assert!(!c.reused.load(Relaxed));
        assert_eq!(c.find("private").len(), 1);
        drop(c);
        let new = root.join("smaller");
        std::fs::create_dir(&new).unwrap();
        let c = make(&new, &data);
        assert!(!c.reused.load(Relaxed));
        assert!(c.find("private").is_empty());
        drop(c);
        std::fs::remove_dir_all(root).unwrap();
    }
    #[test]
    #[ignore = "explicit opt-in full-disk index with private temporary cache"]
    fn cache_benchmark() {
        assert_eq!(std::env::var("AETHER_COUNT_DRIVES").as_deref(), Ok("1"));
        let data = PathBuf::from(std::env::var_os("AETHER_CACHE_BENCH").unwrap());
        assert!(data.join("qa-only.flag").is_file() && data.is_absolute());
        let (paths, drives) = roots(&data, &Options::default());
        let c = Catalog::new(paths, drives, data);
        let t = Instant::now();
        c.initialize(8, false);
        let elapsed = t.elapsed().as_millis();
        let bytes = c.base.read().unwrap().as_ref().unwrap().bytes();
        println!(
            "indexed={} directories={} reused={} checked_fallback={} changes={} skipped={} ready_ms={} complete_ms={} bytes={}",
            c.count.load(Relaxed),
            c.dirs.load(Relaxed),
            c.reused.load(Relaxed),
            c.fallback.load(Relaxed),
            c.repaired.load(Relaxed),
            c.skipped.load(Relaxed),
            c.elapsed_ms(),
            elapsed,
            bytes
        );
        thread::sleep(Duration::from_secs(2));
        for (i, q) in ["AetherNonexistentQaFile98525", "*.pdf", "2026", "a"]
            .iter()
            .enumerate()
        {
            let start = Instant::now();
            let result = c.find(q);
            println!(
                "query={i} hits={} ms={}",
                result.len(),
                start.elapsed().as_millis()
            );
        }
        println!("idle");
        thread::sleep(Duration::from_secs(3));
    }
}
