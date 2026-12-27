//! Read only the current Windows user's properties from Wallpaper Engine.
//! No raw config data, account name, project paths or monitor IDs go to JS.
use crate::{native, wall_library};
use serde_json::Value;
use std::path::{Path, PathBuf};

#[derive(Default)]
pub struct Saved {
    pub state: &'static str,
    pub properties: Value,
}
fn key(path: &Path) -> String {
    let s = path.to_string_lossy().replace('/', "\\").to_lowercase();
    s.strip_prefix(r"\\?\").unwrap_or(&s).to_owned()
}
pub fn config(data: &Path) -> Option<PathBuf> {
    if native::isolated() {
        return (std::env::var("AETHER_ENGINE_TEST").as_deref() == Ok("builtin-scene"))
            .then(|| data.join("test-wall-config.json"));
    }
    let mut files = wall_library::engine_dirs()
        .into_iter()
        .map(|dir| dir.join("config.json"))
        .filter(|file| wall_library::local(file).is_some_and(|f| f.is_file()));
    let first = files.next()?;
    files.next().is_none().then_some(first)
}
pub fn read(path: &Path) -> Option<Value> {
    let text = wall_library::metadata_text(path)?;
    let doc: Value = serde_json::from_str(text.trim_start_matches('\u{feff}')).ok()?;
    let user = std::env::var("USERNAME").ok()?;
    profile(&doc, &user)
}
fn profile(doc: &Value, user: &str) -> Option<Value> {
    let mut found = doc
        .as_object()?
        .iter()
        .filter(|(k, _)| k.to_lowercase() == user.to_lowercase());
    let (_, v) = found.next()?;
    if found.next().is_some() || !v["general"]["wallpaperconfig"].is_object() {
        return None;
    }
    Some(
        serde_json::json!({"selected":v["general"]["wallpaperconfig"]["selectedwallpapers"],"values":v["wproperties"]}),
    )
}
fn belongs(project: &Path, file: &str) -> bool {
    let Some(root) = project.parent() else {
        return false;
    };
    let target = PathBuf::from(file.replace('/', "\\"));
    target.parent().is_some_and(|p| key(p) == key(root)) && target.file_name().is_some()
}
fn selected(doc: &Value) -> impl Iterator<Item = (&str, &str)> {
    doc["selected"]
        .as_object()
        .into_iter()
        .flatten()
        .filter_map(|(location, v)| {
            if location.starts_with("AetherLive-") {
                return None;
            }
            Some((location.as_str(), v["file"].as_str()?))
        })
}
pub fn lookup(doc: &Value, project: &Path) -> Saved {
    let selected: Vec<_> = selected(doc).filter(|(_, s)| belongs(project, s)).collect();
    let mut possible = Vec::new();
    for (path, monitors) in doc["values"].as_object().into_iter().flatten() {
        if !belongs(project, path) {
            continue;
        }
        for (location, params) in monitors.as_object().into_iter().flatten() {
            if !location.starts_with("AetherLive-")
                && params.is_object()
                && (selected.is_empty()
                    || selected
                        .iter()
                        .any(|(loc, _)| loc.eq_ignore_ascii_case(location)))
            {
                possible.push(params)
            }
        }
    }
    if let Some(first) = possible.first() {
        if possible.iter().all(|v| v == first) {
            return Saved {
                state: "matched",
                properties: (*first).clone(),
            };
        }
        return Saved {
            state: "multiple",
            ..Default::default()
        };
    }
    Saved {
        state: if selected.is_empty() {
            "other"
        } else {
            "defaults"
        },
        ..Default::default()
    }
}
pub fn mark_current(dir: &Path, entries: &mut [wall_library::Entry]) {
    let Some(doc) = config(dir).and_then(|p| read(&p)) else {
        return;
    };
    for entry in entries.iter_mut().filter(|e| e.live) {
        if let Some(path) = entry.project.as_ref() {
            entry.current = selected(&doc).any(|(_, file)| belongs(path, file));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn exact_project_and_monitor() {
        let target = Path::new(r"E:\Library\123\project.json");
        let doc = json!({"selected":{"Monitor0":{"file":"e:/library/123/scene.pkg"}},"values":{
        "E:/library/123/scene.pkg":{"Monitor1":{"count":1},"Monitor0":{"count":3},"AetherLive-100":{"count":4}},
        "E:/library/1234/scene.pkg":{"Monitor0":{"count":9}}}});
        assert_eq!(lookup(&doc, target).properties["count"], 3);
        assert_eq!(
            lookup(&doc, Path::new(r"E:\Other\123\project.json")).state,
            "other"
        );
        let mut no_monitor = doc.clone();
        no_monitor["selected"] = json!({});
        assert_eq!(lookup(&no_monitor, target).state, "multiple");
        assert_eq!(
            lookup(&json!({"selected":doc["selected"]}), target).state,
            "defaults"
        );
    }
    #[test]
    fn ignore_foreign_user() {
        let doc =
            json!({"someone":{"general":{"wallpaperconfig":{}},"wproperties":{"private":{}}}});
        assert!(profile(&doc, "different").is_none());
        assert!(profile(&doc, "SOMEONE").is_some());
    }
    #[test]
    #[ignore = "aggregate count only, read installed Wallpaper Engine configuration"]
    fn installed_selection() {
        let file = config(Path::new("")).unwrap();
        let doc = read(&file).unwrap();
        let mut entries = wall_library::scan(&std::env::temp_dir().join("aether-readonly-count"));
        mark_current(Path::new(""), &mut entries);
        let active: Vec<_> = entries.iter().filter(|e| e.current).collect();
        println!("eligible_current_projects={}", active.len());
        for e in active {
            let saved = lookup(&doc, e.project.as_ref().unwrap());
            println!(
                "state={} saved_keys={}",
                saved.state,
                saved.properties.as_object().map_or(0, |v| v.len())
            );
        }
    }
}
