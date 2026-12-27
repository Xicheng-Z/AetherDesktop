//! Project-local, validated Wallpaper Engine controls. Only the current project
//! is addressable. Its directory, CLI target and allowed keys stay in Rust.
use crate::wall_sync;
use crate::{Engine, Res, media, metric, wall_library, we};
use serde::Serialize;
use serde_json::{Value as V, json};
use std::sync::atomic::{AtomicU64, Ordering};
use std::{collections::BTreeMap, path::Path, sync::Mutex};
use tauri::{AppHandle, Emitter, Manager};

type Values = BTreeMap<String, V>;
static WRITER: Mutex<()> = Mutex::new(());
#[derive(Serialize)]
struct Field {
    key: String,
    label: String,
    kind: String,
    initial: V,
    order: i64,
    index: i64,
    min: f64,
    max: f64,
    step: f64,
    options: Vec<V>,
    condition: String,
}
#[derive(Serialize)]
pub struct Panel {
    id: String,
    name: String,
    fields: Vec<Field>,
    values: Values,
    active: bool,
    unsupported: usize,
    state: &'static str,
    synced: usize,
    ignored: usize,
    #[serde(skip)]
    source: Values,
    #[serde(skip)]
    author: Values,
}
fn text(v: &V) -> String {
    v.as_str()
        .unwrap_or_default()
        .chars()
        .filter(|c| !c.is_control())
        .take(160)
        .collect()
}
fn safe(s: &str) -> bool {
    s.len() <= 512
        && !s.chars().any(char::is_control)
        && !s.contains(")~END")
        && !s.contains("RAW~(")
        && !s
            .to_ascii_lowercase()
            .split_whitespace()
            .any(|word| matches!(word, "-location" | "-control" | "-monitor" | "-properties"))
}
fn number(v: &V) -> Option<f64> {
    v.as_f64()
        .or_else(|| v.as_str()?.parse().ok())
        .filter(|n| n.is_finite())
}
fn normalize(f: &Field, v: &V) -> Option<V> {
    match f.kind.as_str() {
        "bool" => v.as_bool().map(V::Bool),
        "combo" => f
            .options
            .iter()
            .any(|o| o["value"] == *v)
            .then(|| v.clone()),
        "color" => {
            let raw = v.as_str()?;
            let rgb = raw
                .split_whitespace()
                .map(str::parse::<f64>)
                .collect::<Result<Vec<_>, _>>()
                .ok()?;
            (rgb.len() == 3 && rgb.iter().all(|v| (0.0..=1.).contains(v)))
                .then(|| V::String(rgb.iter().map(f64::to_string).collect::<Vec<_>>().join(" ")))
        }
        "slider" => {
            let n = v.as_f64()?;
            if !n.is_finite() || n < f.min - 1e-8 || n > f.max + 1e-8 {
                return None;
            }
            let rounded = if (n - f.max).abs() < 1e-9 {
                f.max
            } else {
                f.min + ((n - f.min) / f.step).round() * f.step
            };
            if !rounded.is_finite() {
                return None;
            }
            Some(json!((rounded.clamp(f.min, f.max) * 1e9).round() / 1e9))
        }
        "textinput" => safe(v.as_str()?).then(|| v.clone()),
        _ => None,
    }
}
fn fields(doc: &V) -> (Vec<Field>, usize) {
    let mut fields = Vec::new();
    let mut unsupported = 0;
    let g = &doc["general"];
    let local = |v: &V| {
        let raw = text(v);
        for lang in ["zh-chs", "zh-cn", "zh_CN", "zh", "en-us", "en"] {
            let s = text(&g["localization"][lang][&raw]);
            if !s.is_empty() {
                return s;
            }
        }
        raw
    };
    if let Some(props) = g["properties"].as_object() {
        for (key, p) in props.iter().take(512) {
            let kind = text(&p["type"]);
            if kind == "text" {
                continue;
            }
            if key.is_empty()
                || key.len() > 120
                || !key
                    .chars()
                    .all(|c| c.is_alphanumeric() || c == '_' || c == '-')
                || matches!(key.as_str(), "constructor" | "__proto__" | "prototype")
            {
                unsupported += 1;
                continue;
            }
            let mut f = Field {
                key: key.clone(),
                label: local(&p["text"]),
                kind,
                order: p["order"].as_i64().unwrap_or(0),
                index: p["index"].as_i64().unwrap_or(0),
                initial: p["value"].clone(),
                min: number(&p["min"]).unwrap_or(0.),
                max: number(&p["max"]).unwrap_or(100.),
                step: number(&p["step"]).unwrap_or(if p["fraction"] == true { 0.01 } else { 1. }),
                options: Vec::new(),
                condition: text(&p["condition"]),
            };
            if f.label.is_empty() {
                f.label = key.clone()
            }
            if f.kind == "group" {
                fields.push(f);
                continue;
            }
            if f.kind == "combo"
                && let Some(opts) = p["options"].as_array()
            {
                for o in opts.iter().take(256) {
                    let v = &o["value"];
                    if v.is_number() || v.is_boolean() || v.as_str().is_some_and(safe) {
                        f.options
                            .push(json!({"label":local(&o["label"]),"value":v}));
                    }
                }
            }
            if f.kind == "slider" {
                if f.min >= f.max || f.min.abs() > 1e10 || f.max.abs() > 1e10 || f.step < 1e-9 {
                    unsupported += 1;
                    continue;
                }
                f.initial = json!(number(&f.initial));
            }
            if f.kind == "bool"
                && let Some(s) = f.initial.as_str()
            {
                f.initial = json!(s.parse::<bool>().ok());
            }
            if let Some(default) = normalize(&f, &f.initial) {
                f.initial = default;
                fields.push(f);
            } else {
                unsupported += 1
            }
        }
    }
    fields.sort_by_key(|f| (f.order, f.index));
    (fields, unsupported)
}
fn inherit(fields: &mut Vec<Field>, props: &V) -> (Values, Values, usize) {
    let mut source = Values::new();
    let mut author = Values::new();
    let mut ignored = 0;
    // This engine-provided switch may exist outside general.properties.
    if props["cameraparallax"].is_boolean() && !fields.iter().any(|f| f.key == "cameraparallax") {
        fields.push(Field {
            key: "cameraparallax".into(),
            label: "镜头视差（引擎）".into(),
            kind: "bool".into(),
            initial: V::Bool(true),
            order: 0,
            index: 0,
            min: 0.,
            max: 1.,
            step: 1.,
            condition: String::new(),
            options: vec![],
        });
    }
    for f in fields.iter().filter(|f| f.kind != "group") {
        author.insert(f.key.clone(), f.initial.clone());
    }
    for (key, v) in props.as_object().into_iter().flatten() {
        let Some(f) = fields
            .iter_mut()
            .find(|f| f.key == *key && f.kind != "group")
        else {
            ignored += 1;
            continue;
        };
        let raw = v.get("value").unwrap_or(v);
        let cooked = match f.kind.as_str() {
            "slider" => json!(number(raw)),
            "bool" if raw.is_string() => json!(raw.as_str().and_then(|s| s.parse::<bool>().ok())),
            _ => raw.clone(),
        };
        if let Some(valid) = normalize(f, &cooked) {
            f.initial = valid.clone();
            source.insert(key.clone(), valid);
        } else {
            ignored += 1
        }
    }
    (source, author, ignored)
}
fn identity(path: &Path) -> String {
    wall_library::id("parameters", path)
}
fn load(a: &AppHandle, p: &Path, name: String) -> Res<Panel> {
    let id = identity(p);
    let saved = a.state::<Engine>().store.lock().unwrap().adjustments(&id)?;
    let raw = wall_library::metadata_text(p).ok_or("无法读取壁纸项目")?;
    let doc: V =
        serde_json::from_str(raw.trim_start_matches('\u{feff}')).map_err(|_| "项目格式不可用")?;
    let (mut fields, unsupported) = fields(&doc);
    let data = a.state::<Engine>().store.lock().unwrap().dir.clone();
    let incoming = wall_sync::config(&data)
        .and_then(|config| wall_sync::read(&config))
        .map(|cfg| wall_sync::lookup(&cfg, p))
        .unwrap_or_else(|| wall_sync::Saved {
            state: "unavailable",
            ..Default::default()
        });
    let (source, author, ignored) = inherit(&mut fields, &incoming.properties);
    // Once an upstream profile is matched it is authoritative. Retain old
    // local preferences on disk but never layer them over a matched project.
    let previous: Values = if follows(incoming.state) {
        Values::new()
    } else {
        serde_json::from_str(&saved).unwrap_or_default()
    };
    let values = fields
        .iter()
        .filter_map(|f| normalize(f, previous.get(&f.key)?).map(|v| (f.key.clone(), v)))
        .collect();
    Ok(Panel {
        id,
        name,
        fields,
        values,
        active: we::source().is_some(),
        state: incoming.state,
        synced: source.len(),
        ignored,
        source,
        author,
        unsupported,
    })
}
#[tauri::command]
pub async fn wall_parameters(app: AppHandle) -> Res<Panel> {
    tauri::async_runtime::spawn_blocking(move || {
        let (path, name) = media::project(&app)?;
        if !wall_library::live_project(&path) {
            return Err("原项目不可用，请重新选择壁纸".into());
        }
        load(&app, &path, name)
    })
    .await
    .map_err(|e| e.to_string())?
}
fn merge(panel: &mut Panel, patch: Values, reset: bool) -> Res<Values> {
    let mut send = Values::new();
    if reset {
        for f in &panel.fields {
            if panel.values.remove(&f.key).is_some() {
                send.insert(f.key.clone(), f.initial.clone());
            }
        }
    }
    for (key, v) in patch {
        let f = panel
            .fields
            .iter()
            .find(|f| f.key == key && f.kind != "group")
            .ok_or("未知壁纸参数")?;
        let value = normalize(f, &v).ok_or("参数超出项目允许的范围")?;
        if value == f.initial {
            panel.values.remove(&key);
        } else {
            panel.values.insert(key.clone(), value.clone());
        }
        send.insert(key, value);
    }
    Ok(send)
}
#[tauri::command]
pub async fn wall_adjust(app: AppHandle, id: String, patch: Values, reset: bool) -> Res<bool> {
    tauri::async_runtime::spawn_blocking(move || {
        let _writer = WRITER.lock().unwrap_or_else(|e| e.into_inner());
        let (path, name) = media::project(&app)?;
        if id != identity(&path) || !wall_library::live_project(&path) {
            return Err("壁纸已变化，请重新打开参数".into());
        }
        let mut panel = load(&app, &path, name)?;
        if follows(panel.state) {
            return Err("当前项目直接使用 Wallpaper Engine 设置，请在原软件中调节".into());
        }
        let changed = merge(&mut panel, patch, reset)?;
        if changed.is_empty() {
            return Ok(panel.active);
        }
        let serialized = serde_json::to_string(&panel.values).map_err(|e| e.to_string())?;
        if serialized.encode_utf16().count() > 20000 {
            return Err("参数内容过长".into());
        }
        let json = serde_json::to_string(&changed).map_err(|e| e.to_string())?;
        let active = we::apply_project(&path, &json)?;
        app.state::<Engine>()
            .store
            .lock()
            .unwrap()
            .save_adjustments(&id, &serialized)?;
        metric(&app, "wall_adjust", changed.len() as f64);
        Ok(active)
    })
    .await
    .map_err(|e| e.to_string())?
}
fn follows(state: &str) -> bool {
    matches!(state, "matched" | "defaults")
}
fn effective(panel: &Panel) -> Values {
    if follows(panel.state) {
        panel.source.clone()
    } else {
        panel.values.clone()
    }
}
fn push(app: &AppHandle, p: &Path, values: &Values) -> Res<()> {
    if !values.is_empty() {
        let json = serde_json::to_string(values).map_err(|e| e.to_string())?;
        if we::apply_project(p, &json)? {
            metric(app, "wall_replayed", values.len() as f64);
        }
    }
    Ok(())
}
static WATCH: AtomicU64 = AtomicU64::new(0);
pub fn replay(app: &AppHandle, p: &Path) -> Res<()> {
    let _writer = WRITER.lock().unwrap_or_else(|e| e.into_inner());
    let version = WATCH.fetch_add(1, Ordering::AcqRel) + 1;
    let data = app.state::<Engine>().store.lock().unwrap().dir.clone();
    let config = wall_sync::config(&data);
    let stamp =
        |path: &Path| wall_library::local(path).and_then(|m| Some((m.modified().ok()?, m.len())));
    let mut last = config.as_deref().and_then(stamp);
    let panel = load(app, p, String::new())?;
    push(app, p, &effective(&panel))?;
    let Some(config) = config else { return Ok(()) };
    let mut before = effective(&panel);
    let mut old_state = panel.state;
    let old_defaults = panel.author;
    let a = app.clone();
    let path = p.to_owned();
    std::thread::spawn(move || {
        loop {
            std::thread::sleep(std::time::Duration::from_secs(2));
            if WATCH.load(Ordering::Acquire) != version || we::source().is_none() {
                break;
            }
            let next = stamp(&config);
            if next == last || next.is_none() {
                continue;
            }
            let _writer = WRITER.lock().unwrap_or_else(|e| e.into_inner());
            if WATCH.load(Ordering::Acquire) != version
                || !media::project(&a).is_ok_and(|(p, _)| p == path)
            {
                break;
            }
            let Ok(updated) = load(&a, &path, String::new()) else {
                continue;
            };
            if updated.state == "unavailable" {
                continue;
            }
            if !follows(updated.state) {
                last = next;
                continue;
            }
            let mut changes = Values::new();
            for (k, v) in &updated.source {
                if before.get(k) != Some(v) && !updated.values.contains_key(k) {
                    changes.insert(k.clone(), v.clone());
                }
            }
            for k in before.keys() {
                if !updated.source.contains_key(k)
                    && !updated.values.contains_key(k)
                    && let Some(default) = updated.author.get(k).or_else(|| old_defaults.get(k))
                {
                    changes.insert(k.clone(), default.clone());
                }
            }
            if !follows(old_state) {
                let saved = a
                    .state::<Engine>()
                    .store
                    .lock()
                    .unwrap()
                    .adjustments(&updated.id)
                    .unwrap_or_default();
                if let Ok(locals) = serde_json::from_str::<Values>(&saved) {
                    for key in locals.keys() {
                        if let Some(v) = updated.source.get(key).or_else(|| updated.author.get(key))
                        {
                            changes.insert(key.clone(), v.clone());
                        }
                    }
                }
            }
            if push(&a, &path, &changes).is_err() {
                continue;
            }
            last = next;
            if before != updated.source || old_state != updated.state {
                old_state = updated.state;
                before = updated.source;
                metric(&a, "wall_synced", changes.len() as f64);
                let _ = a.emit_to("main", "wall-synced", ());
            }
        }
    });
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn schema_restricts_edits() {
        let (fields, unsupported) = fields(&json!({"general":{"properties":{
          "toggle":{"value":false,"type":"bool"},"amount":{"value":0.3,"type":"slider","min":0,"max":1,"step":0.001},
          "col":{"value":"0.1 0.2 0.3","type":"color"},
          "preset":{"value":"a","type":"combo","options":[{"value":"a","label":"A"}]},
          "file":{"type":"file","value":"any"}
        }}}));
        assert_eq!((fields.len(), unsupported), (4, 1));
        let mut p = Panel {
            id: String::new(),
            name: String::new(),
            fields,
            values: Values::new(),
            active: false,
            state: "other",
            synced: 0,
            ignored: 0,
            source: Values::new(),
            author: Values::new(),
            unsupported,
        };
        for (k, v) in [
            ("col", json!("1 2 0")),
            ("preset", json!("b")),
            ("toggle", json!("true")),
            ("nope", json!(1)),
            ("amount", json!(-3)),
        ] {
            assert!(merge(&mut p, Values::from([(k.to_string(), v)]), false).is_err());
        }
        let send = merge(
            &mut p,
            Values::from([("amount".into(), json!(0.4321))]),
            false,
        )
        .unwrap();
        assert_eq!(send["amount"], json!(0.432));
        assert_eq!(
            merge(&mut p, Values::new(), true).unwrap()["amount"],
            json!(0.3)
        );
        assert!(p.values.is_empty());
        assert!(!safe("a)~END -location b"));
    }
    #[test]
    #[ignore = "aggregate only, read current installed wallpaper property metadata"]
    fn selected_counts() {
        let db = std::path::PathBuf::from(std::env::var_os("LOCALAPPDATA").unwrap())
            .join("AetherDesktop/aether.sqlite3");
        let db =
            rusqlite::Connection::open_with_flags(db, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
                .unwrap();
        let raw: String = db
            .query_row("SELECT value FROM state WHERE key='wallpaper'", [], |r| {
                r.get(0)
            })
            .unwrap();
        let c: media::Choice = serde_json::from_str(&raw).unwrap();
        assert!(wall_library::live_project(&c.path));
        let doc = wall_library::metadata_text(&c.path).unwrap();
        let (list, unsupported) =
            fields(&serde_json::from_str(doc.trim_start_matches('\u{feff}')).unwrap());
        println!("unsupported={unsupported}");
        for kind in ["bool", "slider", "color", "combo", "group"] {
            println!("{kind}={}", list.iter().filter(|f| f.kind == kind).count());
        }
        assert!(list.iter().any(|f| f.kind != "group"));
    }
}
