//! Immutable, local directory snapshots. Only compact record offsets stay
//! resident. A read-only view is mapped for a query and dropped afterwards.
use super::*;
use crate::file_changes::{self, Stamp, Volume};
use std::{
    fs::{self, File, OpenOptions},
    io::{self, BufWriter, Write},
    os::windows::{fs::OpenOptionsExt, io::AsRawHandle},
};
use windows::Win32::{
    Foundation::{CloseHandle, HANDLE},
    Storage::FileSystem::{FILE_SHARE_DELETE, FILE_SHARE_READ},
    System::Memory::*,
};
const MAGIC: &[u8; 8] = b"AEIDX019";
const HEAD: usize = 36;
static COMMIT: Mutex<()> = Mutex::new(());
#[derive(Serialize, Deserialize)]
struct Header {
    roots: Vec<PathBuf>,
    volumes: Vec<Volume>,
    skipped: usize,
    dirs: usize,
    identity: String,
}
fn identity() -> String {
    format!(
        "{}@{}",
        std::env::var("USERNAME").unwrap_or_default(),
        std::env::var("COMPUTERNAME").unwrap_or_default()
    )
}
pub(super) fn location(data: &Path) -> PathBuf {
    if native::isolated() || cfg!(test) {
        return data.join("file-names-v1.idx");
    }
    let root = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| data.to_owned());
    root.join("AetherDesktop").join(format!(
        "files-{}.idx",
        crate::wall_library::id("index", data)
    ))
}
pub(super) fn forget(data: &Path) {
    let _guard = COMMIT.lock().unwrap();
    let f = location(data);
    if local(&f).is_some_and(|m| m.is_file()) {
        let _ = fs::remove_file(f);
    }
}
fn hash(path: &Path) -> u64 {
    use std::hash::{DefaultHasher, Hasher};
    let mut h = DefaultHasher::new();
    h.write(path.as_os_str().as_encoded_bytes());
    h.finish()
}
struct Mapping {
    file: File,
    size: usize,
}
pub(super) struct View {
    addr: MEMORY_MAPPED_VIEW_ADDRESS,
    len: usize,
}
// The mapping is PAGE_READONLY, has no writable file sharing and outlives
// every borrowed slice. Only the final owner unmaps the read-only view.
unsafe impl Sync for View {}
unsafe impl Send for View {}
impl Drop for View {
    fn drop(&mut self) {
        unsafe {
            let _ = UnmapViewOfFile(self.addr);
        }
    }
}
impl Mapping {
    fn view(&self) -> Option<View> {
        unsafe {
            let h = CreateFileMappingW(
                HANDLE(self.file.as_raw_handle()),
                None,
                PAGE_READONLY,
                0,
                0,
                None,
            )
            .ok()?;
            let addr = MapViewOfFile(h, FILE_MAP_READ, 0, 0, self.size);
            let _ = CloseHandle(h);
            (!addr.Value.is_null()).then_some(View {
                addr,
                len: self.size,
            })
        }
    }
}
impl View {
    fn bytes(&self) -> &[u8] {
        unsafe { std::slice::from_raw_parts(self.addr.Value.cast(), self.len) }
    }
}
pub(super) struct Base {
    map: Mapping,
    offsets: Box<[u64]>,
    sorted: Box<[(u64, u32)]>,
    retired: Box<[AtomicBool]>,
    header: Header,
    pub count: usize,
    pub skipped: usize,
}
pub(super) struct Record<'a> {
    pub path: &'a Path,
    pub data: &'a str,
    pub serial: u64,
    pub count: usize,
    pub stamp: Stamp,
}
fn record(buf: &[u8], off: usize) -> Option<(Record<'_>, usize)> {
    let h = buf.get(off..off + HEAD)?;
    let word = |i| u32::from_le_bytes(h[i..i + 4].try_into().unwrap()) as usize;
    let long = |i| u64::from_le_bytes(h[i..i + 8].try_into().unwrap());
    let start = off + HEAD;
    let sep = start + word(0);
    let end = sep + word(4);
    let path = Path::new(std::str::from_utf8(buf.get(start..sep)?).ok()?);
    let data = std::str::from_utf8(buf.get(sep..end)?).ok()?;
    Some((
        Record {
            path,
            data,
            serial: long(12),
            count: word(8),
            stamp: Stamp {
                id: long(20),
                time: long(28),
            },
        },
        end,
    ))
}
impl Base {
    pub fn len(&self) -> usize {
        self.offsets.len()
    }
    pub fn checkpoints(&self) -> Vec<Volume> {
        self.header.volumes.clone()
    }
    pub fn bytes(&self) -> usize {
        self.map.size
    }
    pub fn view(&self) -> Option<View> {
        self.map.view()
    }
    pub fn at<'a>(&self, view: &'a View, i: usize) -> Option<Record<'a>> {
        if self.retired[i].load(Acquire) {
            return None;
        }
        record(view.bytes(), self.offsets[i] as usize).map(|r| r.0)
    }
    fn index(&self, p: &Path) -> Option<usize> {
        let key = hash(p);
        let i = self.sorted.binary_search_by_key(&key, |v| v.0).ok()?;
        let n = self.sorted[i].1 as usize;
        (!self.retired[n].load(Acquire)).then_some(n)
    }
    pub fn contains(&self, p: &Path) -> bool {
        self.index(p).is_some()
    }
    pub fn row(&self, p: &Path, remove: bool) -> Option<Rows> {
        let i = self.index(p)?;
        let view = self.view()?;
        let r = self.at(&view, i)?;
        if r.path != p {
            return None;
        }
        if remove && self.retired[i].swap(true, AcqRel) {
            return None;
        }
        Some(Rows {
            data: r.data.into(),
            count: r.count,
            serial: r.serial,
            stamp: r.stamp,
        })
    }
    pub fn open(file: &Path, roots: &[PathBuf], volumes: &[Volume]) -> Option<Self> {
        let size = usize::try_from(local(file)?.len()).ok()?;
        if !(16..=16 * 1024 * 1024 * 1024).contains(&size) {
            return None;
        }
        let file = OpenOptions::new()
            .read(true)
            .share_mode(FILE_SHARE_READ.0 | FILE_SHARE_DELETE.0)
            .open(file)
            .ok()?;
        if file.metadata().ok()?.len() != size as u64 {
            return None;
        }
        let map = Mapping { file, size };
        let view = map.view()?;
        let all = view.bytes();
        let bytes = &all[..size - 4];
        if &bytes[..8] != MAGIC {
            return None;
        }
        let mut off = 12 + u32::from_le_bytes(bytes[8..12].try_into().ok()?) as usize;
        let header: Header = serde_json::from_slice(bytes.get(12..off)?).ok()?;
        if header.roots != roots
            || header.identity != identity()
            || header.volumes.len() != volumes.len()
            || header
                .volumes
                .iter()
                .zip(volumes)
                .any(|(a, b)| a.serial != b.serial || a.drive != b.drive)
            || header.dirs > size / HEAD
            || header.dirs > u32::MAX as usize
            || crc32fast::hash(bytes) != u32::from_le_bytes(all[size - 4..].try_into().ok()?)
        {
            return None;
        }
        let mut count = 0usize;
        let mut offsets = Vec::with_capacity(header.dirs);
        let mut sorted = Vec::with_capacity(header.dirs);
        let mut max = 0;
        while off < bytes.len() {
            let (r, end) = record(bytes, off)?;
            if !r.path.is_absolute()
                || r.path
                    .components()
                    .any(|part| matches!(part, std::path::Component::ParentDir))
                || !roots.iter().any(|root| r.path.starts_with(root))
                || r.count > r.data.len()
                || r.serial > u64::MAX / 2
                || offsets.len() >= header.dirs
            {
                return None;
            }
            count = count.checked_add(r.count)?;
            max = max.max(r.serial);
            sorted.push((hash(r.path), offsets.len() as u32));
            offsets.push(off as u64);
            off = end;
        }
        if offsets.len() != header.dirs {
            return None;
        }
        sorted.sort_unstable();
        if sorted.windows(2).any(|w| w[0].0 == w[1].0) {
            return None;
        }
        SEQUENCE.fetch_max(max + 1, Relaxed);
        let retired = (0..offsets.len()).map(|_| AtomicBool::new(false)).collect();
        Some(Self {
            map,
            retired,
            offsets: offsets.into_boxed_slice(),
            sorted: sorted.into_boxed_slice(),
            count,
            skipped: header.skipped,
            header,
        })
    }
    pub fn reconcile(&self, catalog: &Catalog, now: &[Volume]) -> Option<bool> {
        let mut fallback = false;
        let changes = self
            .header
            .volumes
            .iter()
            .zip(now)
            .map(|(old, new)| {
                let diff = file_changes::changes(old, new);
                if diff.is_none() {
                    fallback = true
                }
                (new.drive.as_bytes()[0], diff)
            })
            .collect::<Vec<_>>();
        let mapped = self.view()?;
        let mut dirty = HashSet::new();
        for i in 0..self.len() {
            if catalog.stop.load(Relaxed) {
                return None;
            }
            let r = self.at(&mapped, i)?;
            let drive = r.path.to_str()?.as_bytes().first()?.to_ascii_uppercase();
            let ids = changes
                .iter()
                .find(|(letter, _)| *letter == drive)?
                .1
                .as_ref();
            let changed = if let Some(ids) = ids.filter(|_| r.stamp.id != 0) {
                ids.contains(&r.stamp.id)
            } else {
                file_changes::stamp(r.path) != Some(r.stamp)
            };
            if changed {
                dirty.insert(r.path.to_owned());
            }
        }
        drop(mapped);
        for root in &catalog.roots {
            // A selected root may itself have been replaced while offline.
            if let Some(row) = self.row(root, false) {
                if file_changes::stamp(root) != Some(row.stamp) {
                    dirty.insert(root.clone());
                }
            } else if local(root).is_some_and(|m| m.is_dir()) {
                dirty.insert(root.clone());
            }
        }
        catalog.repaired.store(dirty.len(), Release);
        catalog.fallback.store(fallback, Release);
        for path in dirty {
            if catalog.stop.load(Relaxed) {
                return None;
            }
            catalog.revise(path)
        }
        Some(fallback)
    }
}
struct Writer {
    io: BufWriter<File>,
    crc: crc32fast::Hasher,
    offsets: Vec<u64>,
    sorted: Vec<(u64, u32)>,
    pos: u64,
}
impl Writer {
    fn send(&mut self, b: &[u8]) -> io::Result<()> {
        self.io.write_all(b)?;
        self.pos += b.len() as u64;
        self.crc.update(b);
        Ok(())
    }
    fn put(&mut self, r: Record<'_>) -> io::Result<()> {
        self.sorted.push((hash(r.path), self.offsets.len() as u32));
        self.offsets.push(self.pos);
        let path = r
            .path
            .to_str()
            .ok_or(io::ErrorKind::InvalidData)?
            .as_bytes();
        for n in [path.len(), r.data.len(), r.count] {
            self.send(
                &u32::try_from(n)
                    .map_err(|_| io::ErrorKind::InvalidData)?
                    .to_le_bytes(),
            )?;
        }
        for n in [r.serial, r.stamp.id, r.stamp.time] {
            self.send(&n.to_le_bytes())?;
        }
        self.send(path)?;
        self.send(r.data.as_bytes())
    }
}
pub(super) fn store(c: &Catalog, volumes: &[Volume]) -> Option<Arc<Base>> {
    let file = location(&c.data);
    let dir = file.parent()?;
    fs::create_dir_all(dir).ok()?;
    if !local(dir)?.is_dir() {
        return None;
    }
    let tmp = file.with_extension(format!("{}.{}.tmp", std::process::id(), seq()));
    let stream = OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ.0 | FILE_SHARE_DELETE.0)
        .write(true)
        .create_new(true)
        .open(&tmp)
        .ok()?;
    let result = save(c, volumes, stream).and_then(|base| {
        let _guard = COMMIT.lock().unwrap();
        if c.stop.load(Acquire) {
            return Err(io::ErrorKind::Interrupted.into());
        }
        let mut base = base;
        drop(base.map.file);
        base.map.file = OpenOptions::new()
            .read(true)
            .share_mode(FILE_SHARE_READ.0 | FILE_SHARE_DELETE.0)
            .open(&tmp)?;
        if base.map.file.metadata()?.len() != base.map.size as u64 {
            return Err(io::ErrorKind::InvalidData.into());
        }
        fs::rename(&tmp, &file)?;
        Ok(base)
    });
    let Ok(base) = result else {
        let _ = fs::remove_file(&tmp);
        return None;
    };
    Some(Arc::new(base))
}
fn save(c: &Catalog, volumes: &[Volume], stream: File) -> io::Result<Base> {
    let header = Header {
        roots: c.roots.clone(),
        volumes: volumes.to_vec(),
        dirs: c.dirs.load(Relaxed),
        skipped: c.skipped.load(Relaxed),
        identity: identity(),
    };
    let meta = serde_json::to_vec(&header)?;
    let mut out = Writer {
        io: BufWriter::with_capacity(512 * 1024, stream),
        crc: crc32fast::Hasher::new(),
        offsets: Vec::with_capacity(header.dirs),
        sorted: Vec::with_capacity(header.dirs),
        pos: 0,
    };
    out.send(MAGIC)?;
    out.send(&(meta.len() as u32).to_le_bytes())?;
    out.send(&meta)?;
    if let Some(base) = c.base.read().unwrap().as_ref() {
        let view = base.view().ok_or(io::ErrorKind::InvalidData)?;
        for i in 0..base.len() {
            if c.stop.load(Relaxed) {
                return Err(io::ErrorKind::Interrupted.into());
            }
            if let Some(r) = base.at(&view, i) {
                out.put(r)?;
            }
        }
    }
    for shard in &c.shards {
        for (p, r) in shard.read().unwrap().iter() {
            if c.stop.load(Relaxed) {
                return Err(io::ErrorKind::Interrupted.into());
            }
            out.put(Record {
                path: p,
                data: &r.data,
                count: r.count,
                serial: r.serial,
                stamp: r.stamp,
            })?;
        }
    }
    out.io.write_all(&out.crc.finalize().to_le_bytes())?;
    out.io.flush()?;
    out.io.get_ref().sync_all()?;
    out.sorted.sort_unstable();
    if out.offsets.len() != header.dirs || out.sorted.windows(2).any(|x| x[0].0 == x[1].0) {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let size = out.pos as usize + 4;
    // Reuse the offsets computed while writing. Do not map the entire snapshot
    // back into RAM while the first scan's mutable directory table is live.
    let file = out.io.into_inner().map_err(|e| e.into_error())?;
    Ok(Base {
        map: Mapping { file, size },
        retired: (0..header.dirs).map(|_| AtomicBool::new(false)).collect(),
        offsets: out.offsets.into_boxed_slice(),
        sorted: out.sorted.into_boxed_slice(),
        count: c.count.load(Relaxed),
        skipped: header.skipped,
        header,
    })
}
