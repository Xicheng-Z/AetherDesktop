//! Read-only catalog. The renderer receives opaque IDs, never filesystem
//! paths. Only Steam-discovered projects can be handed to an external
//! engine; neither the gallery nor this scanner executes project code.
use serde::{Deserialize, Serialize};
use std::{
    collections::HashSet,
    ffi::OsStr,
    fs::{self, Metadata},
    io::Read,
    os::windows::{ffi::OsStrExt, fs::MetadataExt},
    path::{Component, Path, PathBuf, Prefix},
};
use winreg::{HKEY, RegKey, enums::*};

const OWN: &str = "本地壁纸";
const ENGINE: &str = "Wallpaper Engine";
const FIXTURES: &str = "EngineFixtures";
const LIMIT: usize = 4096;
const META_BYTES: u64 = 4 * 1024 * 1024;
const BUILTIN_SCENE: &str = r"projects\defaultprojects\shimmering_particles";

#[derive(Clone, Serialize)]
pub struct Entry {
    pub id: String,
    pub title: String,
    pub kind: String,
    pub source: String,
    pub preview: bool,
    pub live: bool,
    pub current: bool,
    #[serde(skip)]
    pub project: Option<PathBuf>,
    #[serde(skip)]
    pub path: Option<PathBuf>,
    #[serde(skip)]
    pub thumb: Option<PathBuf>,
}

fn valid_name(name: &OsStr) -> bool {
    let Some(name) = name.to_str() else {
        return false;
    };
    let base = name
        .split('.')
        .next()
        .unwrap_or("")
        .trim_end()
        .to_ascii_uppercase();
    let device = matches!(
        base.as_str(),
        "AUX" | "CON" | "NUL" | "PRN" | "CONIN$" | "CONOUT$"
    ) || base
        .strip_prefix("COM")
        .or_else(|| base.strip_prefix("LPT"))
        .is_some_and(|n| {
            matches!(
                n,
                "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
            )
        });
    !device
        && !name.is_empty()
        && !name.ends_with([' ', '.'])
        && !name.contains([':', '/', '\\', '"', '<', '>', '*', '?', '|'])
        && !name.chars().any(char::is_control)
}

fn disk_path(path: &Path) -> bool {
    let mut parts = path.components();
    matches!(parts.next(), Some(Component::Prefix(prefix))
        if matches!(prefix.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_)))
        && matches!(parts.next(), Some(Component::RootDir))
        && parts.all(|part| matches!(part, Component::Normal(n) if valid_name(n)))
}

#[link(name = "kernel32")]
unsafe extern "system" {
    #[link_name = "GetDriveTypeW"]
    fn drive_type(root: *const u16) -> u32;
}

fn plain(path: &Path) -> Option<Metadata> {
    let info = fs::symlink_metadata(path).ok()?;
    // FILE_ATTRIBUTE_REPARSE_POINT includes junctions, cloud redirectors,
    // symlinks, and mounted folders. Never descend through any of these.
    (info.file_attributes() & 0x400 == 0).then_some(info)
}

pub(super) fn local(path: &Path) -> Option<Metadata> {
    // Validate the drive and each ancestor before querying its children.
    if !disk_path(path) {
        return None;
    }
    let mut parts = path.ancestors().collect::<Vec<_>>();
    let root = parts.pop()?;
    let wide: Vec<_> = root.as_os_str().encode_wide().chain([0]).collect();
    // Removable, fixed, optical, or RAM disk. Reject mapped remote drives.
    if !matches!(unsafe { drive_type(wide.as_ptr()) }, 2 | 3 | 5 | 6) {
        return None;
    }
    let mut info = plain(root)?;
    for item in parts.into_iter().rev() {
        if !info.is_dir() {
            return None;
        }
        info = plain(item)?;
    }
    Some(info)
}

fn relative(path: &Path) -> bool {
    !path.as_os_str().is_empty()
        && path.components().all(|part| match part {
            Component::CurDir => true,
            Component::Normal(n) => valid_name(n),
            _ => false,
        })
}

/// Only classifies eligible names. Entries from the catalog additionally
/// require a verified local file, including verification of every ancestor.
pub fn media_kind(path: &Path) -> Option<&'static str> {
    if !relative(path) && !disk_path(path) {
        return None;
    }
    match path.extension()?.to_str()?.to_ascii_lowercase().as_str() {
        "png" | "jpg" | "jpeg" | "webp" | "bmp" => Some("image"),
        "gif" => Some("gif"),
        "mp4" | "webm" | "m4v" | "mov" => Some("video"),
        _ => None,
    }
}

fn project_media(root: &Path, value: Option<&str>) -> Option<(PathBuf, &'static str)> {
    let name = value?.replace('/', "\\");
    let part = Path::new(&name);
    if !relative(part) {
        return None;
    }
    let kind = media_kind(part)?;
    let path = root.join(part);
    local(&path)?.is_file().then_some((path, kind))
}

pub(crate) fn metadata_text(path: &Path) -> Option<String> {
    let info = local(path)?;
    if !info.is_file() || info.len() > META_BYTES {
        return None;
    }
    let mut text = String::new();
    fs::File::open(path)
        .ok()?
        .take(META_BYTES + 1)
        .read_to_string(&mut text)
        .ok()?;
    (text.len() <= META_BYTES as usize).then_some(text)
}

fn label(text: &str) -> String {
    let name: String = text
        .trim()
        .chars()
        .filter(|c| !c.is_control())
        .take(128)
        .collect();
    if name.is_empty() || name.contains(":\\") || name.contains(":/") || name.starts_with(r"\\") {
        return "未命名壁纸".into();
    }
    name
}

// Fixed FNV-1a, for stable local lookup only. Local IDs survive moving a
// portable installation. Engine IDs identify a project, not its preview.
pub(crate) fn id(source: &str, key: &Path) -> String {
    let key = key.to_string_lossy().replace('/', "\\").to_lowercase();
    let mut value = 0xcbf29ce484222325u64;
    for byte in source.bytes().chain([0]).chain(key.bytes()) {
        value ^= u64::from(byte);
        value = value.wrapping_mul(0x100000001b3);
    }
    format!("{value:016x}")
}

#[derive(Deserialize)]
struct Project {
    #[serde(rename = "type")]
    kind: Option<String>,
    title: Option<String>,
    preview: Option<String>,
    file: Option<String>,
}

// An installed project may reference an ordinary file or an asset inside
// scene.pkg. Never accept an executable, an absolute path, or a link here.
fn eligible_project(root: &Path, kind: &str, file: Option<&str>) -> bool {
    let Some(file) = file else { return false };
    let name = file.replace('/', "\\");
    let path = Path::new(&name);
    if !relative(path) {
        return false;
    }
    let ext = path
        .extension()
        .and_then(OsStr::to_str)
        .unwrap_or("")
        .to_ascii_lowercase();
    if !matches!(
        (kind, ext.as_str()),
        ("scene", "json" | "pkg") | ("web", "html" | "htm")
    ) {
        return false;
    }
    let target = root.join(path);
    if local(&target).is_some_and(|m| m.is_file()) {
        return true;
    }
    // Some packed scenes declare a virtual "scene.json". A broken link
    // or an existing reparse point must not be treated as an absent file.
    kind == "scene"
        && name.eq_ignore_ascii_case("scene.json")
        && fs::symlink_metadata(&target).is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
        && local(&root.join("scene.pkg")).is_some_and(|m| m.is_file())
}

fn engine_entry(root: &Path, installed: bool) -> Option<Entry> {
    let raw = metadata_text(&root.join("project.json"))?;
    let p: Project = serde_json::from_str(raw.trim_start_matches('\u{feff}')).ok()?;
    let declared = p
        .kind
        .as_deref()
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase();
    let mut thumb = project_media(root, p.preview.as_deref())
        .filter(|(_, kind)| *kind != "video")
        .map(|(path, _)| path);
    let (kind, path) = match declared.as_str() {
        "scene" | "web" => (declared.as_str(), thumb.clone()),
        "video" | "image" | "gif" => match project_media(root, p.file.as_deref()) {
            Some((path, kind)) => {
                if thumb.is_none() && kind != "video" {
                    thumb = Some(path.clone());
                }
                (kind, Some(path))
            }
            None => ("other", thumb.clone()),
        },
        _ => ("other", thumb.clone()),
    };
    let live = installed
        && eligible_project(root, kind, p.file.as_deref())
        && p.preview
            .as_deref()
            .is_none_or(|v| v.is_empty() || thumb.is_some());
    Some(Entry {
        id: id(ENGINE, root),
        current: false,
        live,
        project: live.then(|| root.join("project.json")),
        title: label(p.title.as_deref().unwrap_or_default()),
        source: ENGINE.into(),
        kind: kind.into(),
        preview: thumb.is_some(),
        path,
        thumb,
    })
}

#[derive(Default)]
struct Library {
    entries: Vec<Entry>,
    seen: HashSet<String>,
    visited: usize,
}

impl Library {
    fn add(&mut self, entry: Entry) {
        if self.seen.insert(entry.id.clone()) {
            self.entries.push(entry);
        }
    }

    fn walk(&mut self, root: &Path, dir: &Path, depth: u8, project: bool) {
        if self.entries.len() >= LIMIT
            || self.visited >= LIMIT * 12
            || !local(dir).is_some_and(|m| m.is_dir())
        {
            return;
        }
        if project && let Some(entry) = engine_entry(dir, false) {
            self.add(entry);
            return;
        }
        let Ok(items) = fs::read_dir(dir) else { return };
        for item in items.flatten() {
            if self.entries.len() >= LIMIT || self.visited >= LIMIT * 12 {
                break;
            }
            self.visited += 1;
            let name = item.file_name();
            if !valid_name(&name) || (!project && name.eq_ignore_ascii_case(FIXTURES)) {
                continue;
            }
            let path = item.path();
            let Some(info) = plain(&path) else { continue };
            if info.is_dir() {
                if depth > 0 {
                    self.walk(root, &path, depth - 1, project);
                }
            } else if !project
                && info.is_file()
                && let Some(kind) = media_kind(&path)
            {
                let thumb = (kind != "video").then(|| path.clone());
                self.add(Entry {
                    id: id(OWN, path.strip_prefix(root).unwrap_or(&path)),
                    title: label(path.file_stem().and_then(OsStr::to_str).unwrap_or_default()),
                    source: OWN.into(),
                    live: false,
                    current: false,
                    project: None,
                    kind: kind.into(),
                    preview: thumb.is_some(),
                    path: Some(path),
                    thumb,
                });
            }
        }
    }

    fn projects(&mut self, root: &Path) {
        self.walk(root, root, 3, true);
    }
}

// Steam uses quoted key/value pairs. Modern libraries use a "path" field;
// legacy installations use a numeric key directly followed by the path.
fn vdf_libraries(text: &str) -> Vec<PathBuf> {
    let mut roots = Vec::new();
    for line in text.lines() {
        if line.trim_start().starts_with("//") {
            continue;
        }
        let mut words = line.split('"').skip(1).step_by(2).peekable();
        while let Some(key) = words.next() {
            if (key.eq_ignore_ascii_case("path") || key.parse::<u32>().is_ok())
                && let Some(value) = words.peek()
            {
                let path = PathBuf::from(value.replace(r"\\", r"\"));
                if disk_path(&path) {
                    roots.push(path);
                    if roots.len() >= 64 {
                        return roots;
                    }
                }
            }
        }
    }
    roots
}

fn registry_paths(hive: HKEY, key: &str, value: &str) -> Vec<PathBuf> {
    [KEY_WOW64_64KEY, KEY_WOW64_32KEY]
        .into_iter()
        .filter_map(|view| {
            let key = RegKey::predef(hive)
                .open_subkey_with_flags(key, KEY_READ | view)
                .ok()?;
            let value: String = key.get_value(value).ok()?;
            let path = PathBuf::from(value.trim().trim_matches('"'));
            disk_path(&path).then_some(path)
        })
        .collect()
}

fn builtin_only() -> bool {
    crate::native::isolated()
        && std::env::var_os("AETHER_ENGINE_TEST").as_deref() == Some(OsStr::new("builtin-scene"))
}

fn normalized(path: &Path) -> PathBuf {
    let value = path.to_string_lossy().replace('/', "\\");
    let value = value.strip_prefix(r"\\?\").unwrap_or(&value);
    PathBuf::from(if value.len() > 3 {
        value.trim_end_matches('\\')
    } else {
        value
    })
}

fn candidate_root(path: &Path) -> bool {
    disk_path(path)
        && !path.components().any(|p| {
            matches!(p, Component::Normal(n) if n.eq_ignore_ascii_case("Wallpapers") ||
            n.eq_ignore_ascii_case(FIXTURES))
        })
}

// Registry locations are only hints to Steam roots. An uninstall command,
// display icon or arbitrary install directory is never an executable source.
fn steam_libraries() -> Vec<PathBuf> {
    if crate::native::isolated() && !builtin_only() {
        return vec![];
    }
    let mut roots = registry_paths(HKEY_CURRENT_USER, r"Software\Valve\Steam", "SteamPath");
    roots.extend(registry_paths(
        HKEY_LOCAL_MACHINE,
        r"Software\Valve\Steam",
        "InstallPath",
    ));
    for pf in ["ProgramFiles(x86)", "ProgramFiles"] {
        if let Some(folder) = std::env::var_os(pf) {
            roots.push(PathBuf::from(folder).join("Steam"));
        }
    }
    let mut libraries = Vec::new();
    for folder in registry_paths(
        HKEY_LOCAL_MACHINE,
        r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\Steam App 431960",
        "InstallLocation",
    ) {
        if let Some(root) = folder.ancestors().nth(3)
            && folder
                .as_os_str()
                .eq_ignore_ascii_case(root.join(r"steamapps\common\wallpaper_engine").as_os_str())
        {
            roots.push(root.to_owned());
            libraries.push(root.to_owned());
        }
    }
    let mut seen = HashSet::new();
    for root in roots {
        if !candidate_root(&root)
            || !seen.insert(id("steam", &root))
            || !local(&root.join("steam.exe")).is_some_and(|f| f.is_file())
        {
            continue;
        }
        if let Some(vdf) = metadata_text(&root.join(r"steamapps\libraryfolders.vdf")) {
            libraries.extend(vdf_libraries(&vdf));
        }
        libraries.push(root);
    }
    libraries
        .into_iter()
        .filter(|p| candidate_root(p))
        .map(|p| normalized(&p))
        .filter(|p| {
            seen.insert(id("lib", p)) && local(&p.join("steamapps")).is_some_and(|m| m.is_dir())
        })
        .collect()
}

fn is_engine_manifest(text: &str) -> bool {
    let mut app = false;
    let mut folder = false;
    for line in text.lines() {
        let mut words = line.trim().split('"').skip(1).step_by(2);
        if let (Some(name), Some(value)) = (words.next(), words.next()) {
            if name.eq_ignore_ascii_case("appid") {
                app = value == "431960"
            }
            if name.eq_ignore_ascii_case("installdir") {
                folder = value.eq_ignore_ascii_case("wallpaper_engine")
            }
        }
    }
    app && folder
}

fn verified_engines(libraries: &[PathBuf]) -> Vec<PathBuf> {
    libraries
        .iter()
        .filter_map(|root| {
            let apps = root.join("steamapps");
            let manifest = metadata_text(&apps.join("appmanifest_431960.acf"))?;
            let engine = apps.join(r"common\wallpaper_engine");
            (is_engine_manifest(&manifest)
                && ["wallpaper32.exe", "wallpaper64.exe"]
                    .iter()
                    .any(|n| local(&engine.join(n)).is_some_and(|m| m.is_file())))
            .then_some(engine)
        })
        .collect()
}

pub fn engine_dirs() -> Vec<PathBuf> {
    verified_engines(&steam_libraries())
}

// Only direct children of the established Steam project directories may
// supply a live project. Workshop IDs are numeric. Do not descend into
// each project's assets in search of more project files.
fn installed_children(library: &mut Library, root: &Path, workshop: bool) {
    if !local(root).is_some_and(|m| m.is_dir()) {
        return;
    }
    let Ok(entries) = fs::read_dir(root) else {
        return;
    };
    for item in entries.flatten().take(LIMIT) {
        if library.entries.len() >= LIMIT {
            break;
        }
        let name = item.file_name();
        if !valid_name(&name)
            || (workshop && !name.to_string_lossy().bytes().all(|v| v.is_ascii_digit()))
        {
            continue;
        }
        let path = item.path();
        if candidate_root(&path)
            && plain(&path).is_some_and(|m| m.is_dir())
            && let Some(entry) = engine_entry(&path, true)
        {
            library.add(entry);
        }
    }
}

fn installed(library: &mut Library) {
    let roots = steam_libraries();
    let engines = verified_engines(&roots);
    if crate::native::isolated() {
        if builtin_only() {
            for engine in engines {
                if let Some(entry) = engine_entry(&engine.join(BUILTIN_SCENE), true)
                    && entry.live
                    && entry.kind == "scene"
                {
                    library.add(entry);
                    break;
                }
            }
        }
        return;
    }
    if engines.is_empty() {
        return;
    }
    for root in roots {
        installed_children(
            library,
            &root.join(r"steamapps\workshop\content\431960"),
            true,
        );
    }
    for engine in engines {
        for name in ["defaultprojects", "myprojects"] {
            installed_children(library, &engine.join("projects").join(name), false);
        }
    }
}

/// Re-evaluate discovery and metadata at the point of use. Never authorize
/// based solely on a remembered gallery ID or the caller's directory string.
pub fn original_for_preview(file: &Path) -> Option<Entry> {
    if crate::native::isolated() && !builtin_only() {
        return None;
    }
    let mut library = Library::default();
    installed(&mut library);
    let path = normalized(file);
    let mut matches = library.entries.into_iter().filter(|e| {
        e.live
            && e.project.is_some()
            && e.thumb.as_deref().is_some_and(|p| {
                normalized(p)
                    .as_os_str()
                    .eq_ignore_ascii_case(path.as_os_str())
            })
    });
    let entry = matches.next()?;
    matches.next().is_none().then_some(entry)
}

pub fn live_project(project: &Path) -> bool {
    if !candidate_root(project)
        || !project
            .file_name()
            .is_some_and(|f| f.eq_ignore_ascii_case("project.json"))
        || (crate::native::isolated() && !builtin_only())
    {
        return false;
    }
    let path = normalized(project);
    let mut library = Library::default();
    installed(&mut library);
    library.entries.iter().any(|entry| {
        entry.live
            && entry
                .project
                .as_deref()
                .is_some_and(|p| p.as_os_str().eq_ignore_ascii_case(path.as_os_str()))
    })
}

fn scan_for(dir: &Path, isolated: bool) -> Vec<Entry> {
    let mut library = Library::default();
    let root = dir.join("Wallpapers");
    library.walk(&root, &root, 6, false);
    if isolated {
        library.projects(&root.join(FIXTURES));
    } else {
        installed(&mut library);
    }
    library
        .entries
        .sort_by_cached_key(|e| (e.source != OWN, e.title.to_lowercase(), e.id.clone()));
    library.entries
}

pub fn scan(dir: &Path) -> Vec<Entry> {
    if builtin_only() {
        let mut library = Library::default();
        installed(&mut library);
        return library.entries;
    }
    scan_for(dir, crate::native::isolated())
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Scratch(PathBuf);
    impl Scratch {
        fn new() -> Self {
            let stamp = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos();
            let dir =
                std::env::temp_dir().join(format!("aether-walls-{}-{stamp}", std::process::id()));
            fs::create_dir(&dir).unwrap();
            Self(dir)
        }
        fn write(&self, file: &str, data: &str) {
            let path = self.0.join("Wallpapers").join(file);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, data).unwrap();
        }
    }
    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn accepts_only_media_names_on_local_disks() {
        for ext in ["png", "JPG", "jpeg", "WEBP", "bmp"] {
            assert_eq!(media_kind(Path::new(&format!("test.{ext}"))), Some("image"));
        }
        for ext in ["MP4", "webm", "m4v", "MOV"] {
            assert_eq!(media_kind(Path::new(&format!("test.{ext}"))), Some("video"));
        }
        assert_eq!(media_kind(Path::new(r"C:\Pictures\story.Gif")), Some("gif"));
        for name in [
            r"\\server\share\file.png",
            r"\\?\UNC\server\share\file.mov",
            r"D:\safe\..\escape.mp4",
            r"X:relative.jpg",
            r"\outside.jpeg",
            r"C:\folder\movie.exe:ads.mp4",
            "CON.gif",
            "video.mp4.exe",
            "index.html",
            "scene.pkg",
        ] {
            assert!(media_kind(Path::new(name)).is_none());
        }
        assert!(disk_path(Path::new(r"\\?\C:\test\local")));
        assert!(!relative(Path::new(r"C:\different\picture.jpg")));
        assert!(!relative(Path::new(r"sub\..\elsewhere.gif")));
    }

    #[test]
    fn modern_and_legacy_vdf_paths() {
        let entries = vdf_libraries(
            r#""libraryfolders"
        {
            "0" { "path" "D:\\Games\\Steam" "apps" { "431960" "0" } }
            "1" "E:\\Extra Files"
            "2" { "path" "\\\\host\\share" }
            "3" { "path" "C:\\Users\\..\\outside" }
        }"#,
        );
        assert_eq!(
            entries,
            [
                PathBuf::from(r"D:\Games\Steam"),
                PathBuf::from(r"E:\Extra Files")
            ]
        );
    }

    #[test]
    fn isolated_index_is_stable_and_only_contains_authorized_media() {
        let scratch = Scratch::new();
        scratch.write("one/test.PNG", "");
        scratch.write("sub/a.gif", "");
        scratch.write("plain.m4v", "");
        scratch.write("one/start.cmd", "");
        scratch.write("EngineFixtures/unused.mp4", "");
        scratch.write("EngineFixtures/scene/preview.jpg", "");
        scratch.write("EngineFixtures/scene/payload.mp4", "");
        scratch.write(
            "EngineFixtures/scene/project.json",
            r#"{"type":"scene","title":"Scene","preview":"preview.jpg","file":"payload.mp4"}"#,
        );
        scratch.write("EngineFixtures/clip/assets/film.webm", "");
        scratch.write(
            "EngineFixtures/clip/project.json",
            "\u{feff}{\"type\":\"Video\",\"title\":\"Clip\",\"file\":\"assets/film.webm\"}",
        );
        scratch.write(
            "EngineFixtures/web/project.json",
            r#"{"type":"web","preview":"../../one/test.PNG","file":"index.html"}"#,
        );
        scratch.write("EngineFixtures/invalid/project.json", "{broken");
        let items = scan_for(&scratch.0, true);
        assert_eq!(items.len(), 6);
        assert!(items.iter().all(|e| !e.live && e.project.is_none()));
        assert_eq!(items.iter().filter(|v| v.source == OWN).count(), 3);
        let scene = items.iter().find(|v| v.kind == "scene").unwrap();
        assert!(scene.preview && scene.path == scene.thumb);
        assert!(scene.path.as_ref().unwrap().ends_with("preview.jpg"));
        let clip = items.iter().find(|v| v.title == "Clip").unwrap();
        assert!(clip.kind == "video" && clip.path.as_ref().unwrap().ends_with("film.webm"));
        let web = items.iter().find(|v| v.kind == "web").unwrap();
        assert!(web.path.is_none() && web.thumb.is_none() && !web.preview);
        let json = serde_json::to_string(&items).unwrap();
        assert!(!json.contains("EngineFixtures") && !json.contains("payload.mp4"));
        assert!(!json.contains("\"path\":") && !json.contains("\"thumb\":"));
        assert!(!json.contains("\"project\":") && json.contains("\"live\":false"));
        assert!(
            items
                .iter()
                .all(|v| v.id.len() == 16 && v.id.bytes().all(|b| b.is_ascii_hexdigit()))
        );
        let second = scan_for(&scratch.0, true);
        assert_eq!(json, serde_json::to_string(&second).unwrap());
    }

    #[test]
    fn invalid_video_cannot_load_a_sibling_asset() {
        let scratch = Scratch::new();
        scratch.write("outside.mp4", "");
        scratch.write(
            "EngineFixtures/a/project.json",
            r#"{"type":"video","file":"../../outside.mp4","preview":"unsafe.svg"}"#,
        );
        scratch.write("EngineFixtures/a/unsafe.svg", "");
        let items = scan_for(&scratch.0, true);
        let blocked = items.iter().find(|e| e.source == ENGINE).unwrap();
        assert!(blocked.kind == "other" && blocked.path.is_none() && blocked.thumb.is_none());
    }

    #[test]
    fn only_local_project_assets_of_the_right_type() {
        let scratch = Scratch::new();
        scratch.write("demo/scene.json", "{}");
        scratch.write("demo/index.html", "");
        let path = scratch.0.join("Wallpapers").join("demo");
        assert!(!candidate_root(&path));
        assert!(eligible_project(&path, "scene", Some("scene.json")));
        assert!(eligible_project(&path, "web", Some("index.html")));
        assert!(!eligible_project(&path, "web", Some("scene.json")));
        assert!(!eligible_project(&path, "scene", Some("../scene.json")));
        assert!(!eligible_project(&path, "scene", Some("app.exe")));
        assert!(!live_project(&path.join("project.json")));
    }
    #[test]
    fn steam_manifest_requires_product_and_directory() {
        assert!(is_engine_manifest(
            "\"appid\" \"431960\"\n\"installdir\" \"wallpaper_engine\""
        ));
        assert!(!is_engine_manifest(
            "\"appid\" \"431960\"\n\"installdir\" \"another\""
        ));
        assert!(!is_engine_manifest(
            "\"appid\" \"5\"\n\"installdir\" \"wallpaper_engine\""
        ));
    }

    #[test]
    #[ignore = "read-only aggregate counts for the current Windows installation"]
    fn installed_counts() {
        let mut library = Library::default();
        installed(&mut library);
        println!("projects={}", library.entries.len());
        for kind in ["image", "gif", "video", "scene", "web", "other"] {
            let count = library.entries.iter().filter(|e| e.kind == kind).count();
            println!("{kind}={count}");
        }
        let previews = library.entries.iter().filter(|e| e.preview).count();
        println!("with_preview={previews}");
        println!("live={}", library.entries.iter().filter(|e| e.live).count());
    }
}
