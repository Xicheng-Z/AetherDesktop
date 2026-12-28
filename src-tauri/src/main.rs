#![windows_subsystem = "windows"]
mod actions;
mod desktop;
mod events;
mod file_changes;
mod file_watch;
mod files;
mod flight;
mod glass;
mod icon_cache;
mod media;
mod media_stream;
mod model;
mod native;
mod probe;
mod shelf;
mod shell;
mod stage;
mod store;
mod studio;
mod tune;
mod ui;
mod wall_library;
mod wall_sync;
mod wallpaper;
mod we;
mod workspace;
use model::*;
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    io::Write,
    path::PathBuf,
    sync::{
        Mutex, RwLock,
        atomic::{AtomicBool, AtomicIsize, AtomicU64, Ordering::*},
    },
    time::Instant,
};
use store::Store;
use tauri::{AppHandle, Emitter, Manager, State};
type Res<T> = Result<T, String>;
struct Engine {
    files: files::Index,
    media: Mutex<media::Media>,
    store: Mutex<Store>,
    stage: Mutex<stage::Session>,
    live: Mutex<Vec<Window>>,
    actions: RwLock<Vec<actions::Action>>,
    icons: Mutex<icon_cache::IconCache>,
    picked: Mutex<HashMap<String, App>>,
    keys: Mutex<events::Keys>,
    panel: Mutex<ui::Panel>,
    dock: Mutex<ui::Dock>,
    dock_handle: AtomicIsize,
    dock_ready: AtomicBool,
    peek: AtomicBool,
    last_fg: AtomicIsize,
    paused: AtomicBool,
    quiet: AtomicBool,
    indexing: AtomicBool,
    busy: AtomicBool,
    cancel: AtomicU64,
    hardware: bool,
    index_again: AtomicBool,
    metrics: Option<Mutex<std::fs::File>>,
}
fn settings_for(a: &AppHandle) -> Settings {
    a.state::<Engine>()
        .store
        .lock()
        .unwrap()
        .profile
        .settings
        .clone()
}
fn profile(a: &AppHandle) -> Profile {
    a.state::<Engine>().store.lock().unwrap().profile.clone()
}
fn watch_flags(a: &AppHandle) -> (Settings, bool, bool) {
    let st = a.state::<Engine>();
    let s = st.store.lock().unwrap().profile.settings.clone();
    let p = st.paused.load(Acquire);
    let watch = !p && !st.quiet.load(Acquire) && (s.dock || (s.workspace && s.stage));
    (s, p, watch)
}
fn eco(a: &AppHandle) -> bool {
    let st = a.state::<Engine>();
    st.quiet.load(Acquire) || st.store.lock().unwrap().profile.settings.eco
}
fn metric(a: &AppHandle, key: &str, value: f64) {
    if let Some(log) = &a.state::<Engine>().metrics {
        let _ = writeln!(log.lock().unwrap(), "{},{},{:.4}", store::now(), key, value);
    }
}
fn keys_changed(a: &AppHandle, keys: events::Keys) {
    *a.state::<Engine>().keys.lock().unwrap() = keys;
    notify(a);
}
fn pause(a: &AppHandle, value: bool) {
    let st = a.state::<Engine>();
    st.paused.store(value, Release);
    if value && st.stage.lock().unwrap().active != 0 {
        let _ = stage::end(a, false);
    }
    if value {
        st.cancel.fetch_add(1, AcqRel);
        files::start(a, true);
    }
    st.quiet.store(false, Release);
    st.peek.store(false, Release);
    if !value {
        st.store.lock().unwrap().recovery.clear();
        if settings_for(a).launcher {
            index(a)
        }
    }
    let page = st.panel.lock().unwrap().route.page.clone();
    if value && matches!(page.as_str(), "menu" | "launcher") {
        ui::hide(a)
    }
    events::rebind();
    notify(a)
}
#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
struct Snapshot {
    diagnostics: bool,
    stage: Option<stage::State>,
    hardware: bool,
    profile: Profile,
    paused: bool,
    quiet: bool,
    autostart: bool,
    undo: bool,
    keys: events::Keys,
    recovery: String,
    screens: Vec<Screen>,
    indexed: usize,
    indexing: bool,
    dir: String,
}
#[tauri::command]
fn snapshot(state: State<Engine>, window: tauri::WebviewWindow) -> Snapshot {
    snapshot_for(&state, window.label() == "dock")
}
fn snapshot_for(state: &Engine, dock: bool) -> Snapshot {
    let stage = (!dock).then(|| stage::snapshot(state));
    let store = state.store.lock().unwrap();
    Snapshot {
        stage,
        diagnostics: state.metrics.is_some(),
        hardware: state.hardware,
        profile: if dock {
            Profile {
                settings: store.profile.settings.clone(),
                pins: store.profile.pins.clone(),
                spaces: vec![],
            }
        } else {
            store.profile.clone()
        },
        paused: state.paused.load(Acquire),
        quiet: state.quiet.load(Acquire),
        autostart: shell::autostart(),
        undo: store.undo.is_some(),
        keys: state.keys.lock().unwrap().clone(),
        recovery: store.recovery.clone(),
        screens: native::screens(),
        indexed: state
            .actions
            .read()
            .unwrap()
            .iter()
            .filter(|v| v.kind == "app")
            .count(),
        indexing: state.indexing.load(Acquire),
        dir: store.dir.display().to_string(),
    }
}
fn notify(a: &AppHandle) {
    let st = a.state::<Engine>();
    let mut data = snapshot_for(&st, false);
    let _ = a.emit_to("main", "profile", &data);
    data.profile.spaces.clear();
    data.stage = None;
    let _ = a.emit_to("dock", "profile", &data);
    ui::update_tray(a);
    events::refresh();
}
fn index(a: &AppHandle) {
    files::start(a, false);
    let state = a.state::<Engine>();
    if state.indexing.swap(true, AcqRel) {
        state.index_again.store(true, Release);
        return;
    }
    let a = a.clone();
    std::thread::spawn(move || {
        let begin = Instant::now();
        let entries = actions::catalog(shell::installed());
        let st = a.state::<Engine>();
        *st.actions.write().unwrap() = entries;
        st.indexing.store(false, Release);
        metric(&a, "index_ms", begin.elapsed().as_secs_f64() * 1000.);
        notify(&a);
        if st.index_again.swap(false, AcqRel)
            && !st.paused.load(Acquire)
            && settings_for(&a).launcher
        {
            index(&a)
        }
    });
}
#[tauri::command]
fn ready(app: AppHandle, window: tauri::WebviewWindow) -> serde_json::Value {
    let st = app.state::<Engine>();
    metric(&app, &format!("ready_{}", window.label()), 1.);
    if window.label() == "dock" {
        st.dock_ready.store(true, Release);
        events::refresh();
        serde_json::json!(*st.dock.lock().unwrap())
    } else {
        let mut panel = st.panel.lock().unwrap();
        panel.ready = true;
        panel.editing = false;
        serde_json::json!({"page":panel.route,"pending":panel.pending.take()})
    }
}
#[tauri::command]
fn editing(state: State<Engine>, seq: u64, active: bool) {
    let mut panel = state.panel.lock().unwrap();
    if panel.route.seq == seq {
        panel.editing = active;
    }
}
#[tauri::command]
fn navigate(app: AppHandle, page: String, path: Option<String>) {
    ui::open(&app, &page, path.as_deref().unwrap_or(""), None)
}
#[tauri::command]
fn reveal(app: AppHandle, seq: u64, height: i32) -> Res<()> {
    ui::show(&app, seq, height)
}
#[tauri::command]
fn timings(app: AppHandle, key: String, samples: Vec<f64>) {
    if !matches!(
        key.as_str(),
        "hover_frame_ms" | "hover_first_ms" | "search_ipc_ms" | "search_raf_ms"
    ) {
        return;
    }
    for v in samples
        .into_iter()
        .take(180)
        .filter(|v| v.is_finite() && *v >= 0. && *v < 10000.)
    {
        metric(&app, &key, v);
    }
}
#[tauri::command]
fn painted(app: AppHandle, seq: u64) {
    let st = app.state::<Engine>();
    let mut p = st.panel.lock().unwrap();
    if p.measured && p.route.seq == seq {
        p.measured = false;
        if let Some(t) = p.start {
            metric(&app, "hot_raf_ms", t.elapsed().as_secs_f64() * 1000.)
        }
    }
}
#[tauri::command]
fn dismiss(app: AppHandle) {
    ui::hide(&app)
}
#[tauri::command]
fn peek(state: State<Engine>, active: bool) {
    if state.peek.swap(active, AcqRel) != active {
        events::geometry()
    }
}
#[tauri::command]
fn list_windows() -> Vec<Window> {
    native::windows()
}
#[tauri::command]
async fn icons(app: AppHandle, paths: Vec<String>) -> Res<HashMap<String, String>> {
    tauri::async_runtime::spawn_blocking(move || {
        let st = app.state::<Engine>();
        let mut live = None;
        let mut result = HashMap::new();
        for path in paths.into_iter().take(100) {
            if let Some(v) = st.icons.lock().unwrap().get(&path).cloned() {
                result.insert(path, v);
                continue;
            }
            let allowed = st.actions.read().unwrap().iter().any(|v| v.path == path)
                || st.picked.lock().unwrap().contains_key(&path)
                || {
                    let db = st.store.lock().unwrap();
                    db.profile.pins.iter().any(|v| v.path == path)
                        || db
                            .profile
                            .spaces
                            .iter()
                            .flat_map(|v| &v.windows)
                            .any(|w| w.app.path == path)
                }
                || st
                    .dock
                    .lock()
                    .unwrap()
                    .groups
                    .iter()
                    .any(|v| v.app.path == path)
                || live
                    .get_or_insert_with(native::windows)
                    .iter()
                    .any(|w| w.app.path == path);
            if !allowed || path.is_empty() {
                continue;
            }
            let data = shell::icon(&path).unwrap_or_default();
            {
                let mut cache = st.icons.lock().unwrap();
                cache.insert(path.clone(), data.clone());
            }
            result.insert(path, data);
        }
        result
    })
    .await
    .map_err(|e| e.to_string())
}
fn save(app: &AppHandle, edit: impl FnOnce(&mut Profile) -> Res<()>) -> Res<()> {
    let st = app.state::<Engine>();
    let settings;
    let bindings;
    let launcher_changed;
    {
        let mut db = st.store.lock().unwrap();
        let mut p = db.profile.clone();
        edit(&mut p)?;
        settings = p.settings != db.profile.settings;
        launcher_changed = p.settings.launcher != db.profile.settings.launcher;
        bindings = p.spaces.iter().map(|v| (&v.id, v.binding(), &v.name)).ne(db
            .profile
            .spaces
            .iter()
            .map(|v| (&v.id, v.binding(), &v.name)));
        if db.profile.settings.workspace && !p.settings.workspace {
            st.cancel.fetch_add(1, AcqRel);
        }
        db.save(p)?;
    }
    if launcher_changed {
        files::start(app, true);
    }
    if bindings || settings {
        events::rebind();
    }
    if settings {
        let cfg = settings_for(app);
        let should_end = {
            let s = st.stage.lock().unwrap();
            s.active != 0 && (!cfg.workspace || !cfg.stage || s.automatic != cfg.stage_auto)
        };
        if should_end {
            stage::end(app, false)?;
        }
        ui::material(app);
        desktop::refresh_media();
        st.peek.store(false, Release);
        if settings_for(app).launcher
            && !st.paused.load(Acquire)
            && st.actions.read().unwrap().iter().all(|v| v.kind != "app")
        {
            index(app)
        }
    }
    notify(app);
    Ok(())
}
#[tauri::command]
fn preferences(app: AppHandle, settings: Settings) -> Res<()> {
    save(&app, |p| {
        p.settings = settings;
        Ok(())
    })
}
fn return_to_desktop(app: &AppHandle) -> Res<()> {
    let state = app.state::<Engine>();
    if state.busy.load(Acquire) {
        return Err("请等待布局还原完成".into());
    }
    let cfg = settings_for(app);
    if !cfg.stage_desktop || !cfg.workspace || !cfg.stage {
        save(app, |profile| {
            profile.settings.stage_desktop = true;
            profile.settings.workspace = true;
            profile.settings.stage = true;
            Ok(())
        })?;
    }
    if state.paused.load(Acquire) || state.quiet.load(Acquire) {
        pause(app, false);
    }
    ui::hide(app);
    events::immediate();
    desktop::reenter();
    metric(app, "desktop_return", 1.);
    Ok(())
}
#[tauri::command]
fn control(app: AppHandle, action: String) -> Res<()> {
    let st = app.state::<Engine>();
    match action.as_str() {
        "pause" => pause(&app, !st.paused.load(Acquire)),
        "wake" => {
            st.quiet.store(false, Release);
            events::rebind();
            notify(&app)
        }
        "desktop" => return_to_desktop(&app)?,
        "exit" => app.exit(0),
        "cancel-restore" => {
            st.cancel.fetch_add(1, AcqRel);
        }
        "startup" => {
            shell::startup(!shell::autostart()).map_err(|e| e.to_string())?;
            notify(&app)
        }
        "reset-keys" => save(&app, |p| {
            let s = Settings::default();
            p.settings.hotkey = s.hotkey;
            p.settings.fallback = s.fallback;
            p.settings.switch_key = s.switch_key;
            Ok(())
        })?,
        "reset" => {
            save(&app, |p| {
                p.settings = Settings::default();
                p.pins.clear();
                Ok(())
            })?;
            if shell::autostart() {
                shell::startup(false).map_err(|e| e.to_string())?;
            }
            notify(&app)
        }
        "clear" => {
            st.store.lock().unwrap().clear_history()?;
            notify(&app)
        }
        "reload-dock" => {
            st.icons.lock().unwrap().clear();
            let _ = app.emit_to("dock", "reload-icons", ());
            st.peek.store(false, Release);
            events::refresh();
        }
        "reload-launcher" => {
            events::rebind();
            index(&app);
            notify(&app);
        }
        "reload-workspace" => {
            st.store.lock().unwrap().reload_spaces()?;
            events::rebind();
            notify(&app);
        }
        "reindex" => {
            index(&app);
            notify(&app)
        }
        "material" => ui::material(&app),
        "folder" => {
            let dir = st.store.lock().unwrap().dir.clone();
            std::process::Command::new("explorer.exe")
                .arg(dir)
                .spawn()
                .map_err(|e| e.to_string())?;
        }
        _ => return Err("未知操作".into()),
    }
    Ok(())
}
#[tauri::command]
fn pin(app: AppHandle, path: String, position: i32) -> Res<()> {
    let picked = app
        .state::<Engine>()
        .picked
        .lock()
        .unwrap()
        .get(&path)
        .cloned();
    let running = picked.or_else(|| {
        native::windows()
            .into_iter()
            .find(|w| w.app.path.eq_ignore_ascii_case(&path))
            .map(|v| v.app)
    });
    save(&app, |p| {
        let existing = p
            .pins
            .iter()
            .position(|v| v.path.eq_ignore_ascii_case(&path))
            .map(|i| p.pins.remove(i));
        if position >= 0 {
            let item = existing.or(running).ok_or("应用已关闭，请刷新后重试")?;
            p.pins.insert((position as usize).min(p.pins.len()), item);
        }
        Ok(())
    })
}
#[tauri::command]
async fn dock_action(
    app: AppHandle,
    path: String,
    target: Option<Window>,
    minimize: bool,
) -> Res<()> {
    if !watch_flags(&app).2 || !settings_for(&app).dock {
        return Err("Dock 已暂停".into());
    }
    let live: Vec<_> = native::windows()
        .into_iter()
        .filter(|w| w.app.path.eq_ignore_ascii_case(&path))
        .collect();
    let selected = if let Some(h) = &target {
        Some(
            live.iter()
                .find(|w| w.same_live(h))
                .ok_or("窗口已关闭或身份已变化")?,
        )
    } else if live.len() == 1 {
        live.first()
    } else {
        None
    };
    if let Some(w) = selected {
        let active = native::foreground() == w.hwnd;
        if !stage::activate_member(&app, w, target.is_some())? {
            native::activate(w, minimize && active)?;
        } else {
            return Ok(());
        }
        if target.is_some() {
            ui::hide(&app)
        }
    } else if live.is_empty() && profile(&app).pins.iter().any(|v| v.path == path) {
        launch_local(path).await?;
    } else if !live.is_empty() {
        ui::open(&app, "menu", &path, None)
    } else {
        return Err("应用已关闭".into());
    }
    events::refresh();
    Ok(())
}
#[tauri::command]
async fn search(app: AppHandle, query: String, files_only: Option<bool>) -> Vec<actions::Action> {
    tauri::async_runtime::spawn_blocking(move || {
        let begin = Instant::now();
        let st = app.state::<Engine>();
        let only = files_only.unwrap_or(false);
        let out = {
            let db = st.store.lock().unwrap();
            if st.paused.load(Acquire) || !db.profile.settings.launcher {
                return vec![];
            }
            if only {
                vec![]
            } else {
                actions::search(
                    &st.actions.read().unwrap(),
                    &db.profile.spaces,
                    &db.profile.pins,
                    &db.history,
                    &query,
                    db.profile.settings.workspace,
                )
            }
        };
        let hits = files::find(&app, &query);
        let result = if only {
            hits.into_iter().map(|(_, a)| a).collect()
        } else {
            actions::combine(out, hits, &query)
        };
        metric(&app, "search_ms", begin.elapsed().as_secs_f64() * 1000.);
        result
    })
    .await
    .unwrap_or_default()
}
async fn launch_local(target: String) -> Res<()> {
    tauri::async_runtime::spawn_blocking(move || shell::in_sta(|| native::launch(&target)))
        .await
        .map_err(|e| e.to_string())?
}
#[tauri::command]
async fn execute(app: AppHandle, id: String) -> Res<()> {
    let st = app.state::<Engine>();
    if st.paused.load(Acquire) || !settings_for(&app).launcher {
        return Err("启动器已关闭".into());
    }
    let action = st
        .actions
        .read()
        .unwrap()
        .iter()
        .find(|a| a.id == id)
        .cloned();
    let action = action
        .or_else(|| {
            st.store
                .lock()
                .unwrap()
                .profile
                .pins
                .iter()
                .find(|p| id.strip_prefix("app:") == Some(p.path.as_str()))
                .map(actions::Action::pin)
        })
        .ok_or("索引已更新，请重新搜索")?;
    if action.kind == "panel" {
        ui::open(&app, &action.target, "", None)
    } else {
        let seq = st.panel.lock().unwrap().route.seq;
        launch_local(action.target).await?;
        let same = st.panel.lock().unwrap().route.seq == seq;
        if same {
            ui::hide(&app)
        }
    }
    st.store.lock().unwrap().used(&id)
}
#[tauri::command]
fn space_save(app: AppHandle, mut space: Space, resnapshot: bool) -> Res<()> {
    if space.id.is_empty() {
        space.id = store::now().to_string()
    }
    if resnapshot {
        let live = native::windows();
        let mut used = std::collections::HashSet::new();
        for w in &mut space.windows {
            if !used.insert(w.hwnd) {
                return Err("窗口重复".into());
            }
            *w = live
                .iter()
                .find(|v| v.same_live(w))
                .ok_or("窗口已变化，请刷新后重新选择")?
                .clone();
        }
    }
    save(&app, |p| {
        if let Some(old) = p.spaces.iter_mut().find(|v| v.id == space.id) {
            if !resnapshot {
                space.windows = old.windows.clone();
            }
            *old = space;
        } else if resnapshot {
            p.spaces.push(space)
        } else {
            return Err("工作空间不存在".into());
        }
        Ok(())
    })
}
#[tauri::command]
fn space_key(app: AppHandle, id: String, key: String) -> Res<()> {
    save(&app, |p| {
        let s = p
            .spaces
            .iter_mut()
            .find(|s| s.id == id)
            .ok_or("工作空间已删除")?;
        s.shortcut = 0;
        s.direct_key = key;
        Ok(())
    })
}
#[tauri::command]
fn space_delete(app: AppHandle, id: String) -> Res<()> {
    save(&app, |p| {
        p.spaces.retain(|v| v.id != id);
        Ok(())
    })
}
#[tauri::command]
fn plan(app: AppHandle, id: String) -> Res<workspace::Plan> {
    let st = app.state::<Engine>();
    if st.paused.load(Acquire) || !settings_for(&app).workspace {
        return Err("工作空间已暂停".into());
    }
    {
        let s = st.stage.lock().unwrap();
        if s.active != 0 && !s.automatic {
            return Err("请先在台前调度中结束分组并还原布局".into());
        }
    }
    let db = st.store.lock().unwrap();
    let saved = if id == "undo" {
        db.undo.clone()
    } else {
        db.profile.spaces.iter().find(|v| v.id == id).cloned()
    }
    .ok_or("找不到布局")?;
    drop(db);
    Ok(workspace::plan(saved, &native::windows(), id == "undo"))
}
#[tauri::command]
async fn restore(
    app: AppHandle,
    id: String,
    version: Space,
    choices: Vec<workspace::Choice>,
) -> Res<workspace::Report> {
    let state = app.state::<Engine>();
    let epoch = state.cancel.load(Acquire);
    let current = plan(app.clone(), id.clone())?;
    if current.space != version {
        return Err("布局已更改，请重新选择".into());
    }
    {
        let stage = state.stage.lock().unwrap();
        if (stage.active != 0 && !stage.automatic) || state.busy.swap(true, AcqRel) {
            return Err("请先结束台前调度或等待当前恢复结束".into());
        }
    }
    let a = app.clone();
    let started = Instant::now();
    let result = tauri::async_runtime::spawn_blocking(move || {
        let st = a.state::<Engine>();
        // Yield ownership only after a confirmed workspace operation, never
        // while previewing an ambiguous or missing window.
        if settings_for(&a).stage_auto && settings_for(&a).stage {
            save(&a, |p| {
                p.settings.stage_auto = false;
                Ok(())
            })?;
            if st.store.lock().unwrap().stage.is_some() {
                return Err("部分调度窗口待还原，请先重试".into());
            }
        }
        let older = st.store.lock().unwrap().undo.clone();
        workspace::apply(
            &current,
            &choices,
            st.quiet.load(Acquire),
            |prior| {
                let restore_old = !current.undo && prior.is_none();
                st.store
                    .lock()
                    .unwrap()
                    .save_undo(if restore_old { older.clone() } else { prior })
            },
            || st.paused.load(Acquire) || st.cancel.load(Acquire) != epoch,
        )
    })
    .await;
    state.busy.store(false, Release);
    metric(
        &app,
        if id == "undo" {
            "undo_ms"
        } else {
            "restore_ms"
        },
        started.elapsed().as_secs_f64() * 1000.,
    );
    let mut report = match result.map_err(|e| e.to_string())? {
        Ok(r) => r,
        Err(e) => {
            notify(&app);
            return Err(e);
        }
    };
    metric(&app, "verified_windows", report.applied as f64);
    metric(&app, "skipped_windows", report.skipped as f64);
    metric(&app, "requested_launches", report.launched as f64);
    metric(&app, "cancelled", u8::from(report.cancelled) as f64);
    if report.applied > 0 && !state.paused.load(Acquire) && state.cancel.load(Acquire) == epoch {
        state.quiet.store(version.quiet, Release);
        events::rebind();
        if id != "undo"
            && let Err(e) = state.store.lock().unwrap().used(&format!("space:{id}"))
        {
            report
                .notes
                .push(format!("布局已应用，使用记录写入失败 · {e}"));
        }
    }
    notify(&app);
    Ok(report)
}
#[derive(Deserialize, Serialize)]
struct Export {
    format: String,
    profile: Profile,
}
#[tauri::command]
async fn transfer(app: AppHandle, export: bool) -> Res<bool> {
    let owner = ui::hwnd(&app, "main").ok_or("窗口不可用")?.0 as isize;
    let file = tauri::async_runtime::spawn_blocking(move || {
        shell::dialog(
            native::handle(owner),
            if export {
                shell::Selection::Export
            } else {
                shell::Selection::Import
            },
        )
        .map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())??;
    let Some(path) = file else { return Ok(false) };
    if !path
        .extension()
        .is_some_and(|s| s.eq_ignore_ascii_case("json"))
    {
        return Err("请选择 JSON 文件".into());
    }
    if export {
        let data = serde_json::to_vec_pretty(&Export {
            format: "aether-1".into(),
            profile: profile(&app),
        })
        .map_err(|e| e.to_string())?;
        std::fs::write(path, data).map_err(|e| e.to_string())?;
    } else {
        if path.metadata().map_err(|e| e.to_string())?.len() > 12 * 1024 * 1024 {
            return Err("文件过大".into());
        }
        let mut data: Export =
            serde_json::from_slice(&std::fs::read(path).map_err(|e| e.to_string())?)
                .map_err(|e| e.to_string())?;
        if data.format != "aether-1" {
            return Err("无法识别的配置版本".into());
        }
        for w in data
            .profile
            .spaces
            .iter_mut()
            .flat_map(|s| s.windows.iter_mut())
        {
            w.hwnd = 0;
            w.pid = 0;
            w.born.clear();
        }
        save(&app, |p| {
            *p = data.profile;
            Ok(())
        })?;
    }
    Ok(true)
}
fn data_dir() -> PathBuf {
    let dir = std::env::current_exe()
        .unwrap()
        .parent()
        .unwrap()
        .to_owned();
    if dir.join("portable.flag").is_file() {
        dir.join("data")
    } else {
        PathBuf::from(std::env::var_os("LOCALAPPDATA").unwrap()).join("AetherDesktop")
    }
}
fn run() -> Result<(), Box<dyn std::error::Error>> {
    if events::running() {
        return Ok(());
    }
    let dir = data_dir();
    let first = !dir.join("aether.sqlite3").exists();
    let db = Store::open(dir.clone())?;
    let recovering = !db.recovery.is_empty();
    let args: Vec<_> = std::env::args().collect();
    let diagnostics = args.iter().any(|v| v == "--diagnostics");
    let metrics = if diagnostics {
        Some(Mutex::new(
            std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(dir.join("metrics.csv"))?,
        ))
    } else {
        None
    };
    // Seed the route before either WebView can report ready.
    let mut initial = ui::Panel::default();
    let media = media::Media::new(db.load_media()?);
    let offer_original = media.upgrade && !recovering && !args.iter().any(|s| s == "--background");
    if recovering
        || offer_original
        || (!args.iter().any(|v| v == "--background")
            && (first || args.iter().any(|v| v == "--settings")))
    {
        initial.route = ui::Page {
            page: "settings".into(),
            path: if offer_original {
                "wallpaper".into()
            } else {
                String::new()
            },
            seq: 1,
        };
    }
    let hardware = db.profile.settings.hardware;
    let engine = Engine {
        files: Default::default(),
        media: Mutex::new(media),
        hardware,
        cancel: Default::default(),
        index_again: Default::default(),
        store: Mutex::new(db),
        stage: Default::default(),
        live: Default::default(),
        actions: RwLock::new(actions::catalog(vec![])),
        icons: Default::default(),
        picked: Default::default(),
        keys: Default::default(),
        panel: Mutex::new(initial),
        dock: Default::default(),
        dock_handle: Default::default(),
        dock_ready: Default::default(),
        peek: Default::default(),
        last_fg: AtomicIsize::new(native::foreground()),
        paused: AtomicBool::new(recovering),
        quiet: Default::default(),
        indexing: Default::default(),
        busy: Default::default(),
        metrics,
    };
    tauri::Builder::default()
        .manage(engine)
        .register_asynchronous_uri_scheme_protocol("aether-wall", |ctx, request, responder| {
            let app = ctx.app_handle().clone();
            let label = ctx.webview_label().to_owned();
            tauri::async_runtime::spawn_blocking(move || {
                responder.respond(media::serve(&app, &label, &request))
            });
        })
        .invoke_handler(tauri::generate_handler![
            tune::wall_parameters,
            tune::wall_adjust,
            media::wall_live,
            media::wall_info,
            media::wall_library,
            media::wall_pick,
            media::wall_choose,
            media::wall_pause,
            media::wall_payload,
            media::wall_status,
            snapshot,
            ready,
            navigate,
            editing,
            reveal,
            painted,
            timings,
            dismiss,
            peek,
            list_windows,
            icons,
            preferences,
            control,
            pin,
            dock_action,
            files::file_status,
            files::file_scope,
            files::open_item,
            search,
            execute,
            space_save,
            studio::pick_program,
            studio::programs,
            studio::known_program,
            studio::save_layout,
            stage::stage_start,
            stage::stage_change,
            stage::stage_enroll,
            space_delete,
            space_key,
            plan,
            restore,
            transfer
        ])
        .setup(move |app| {
            let a = app.handle();
            for config in &app.config().app.windows {
                let builder = tauri::WebviewWindowBuilder::from_config(a, config)?.data_directory(
                    dir.join(if hardware {
                        "WebView2-Hardware"
                    } else {
                        "WebView2"
                    }),
                );
                let builder = if hardware {
                    builder
                } else {
                    // Both surfaces load the same local application origin. Let WebView2
                    // reuse its renderer; keep the browser sandbox and GPU opt-in.
                    builder.additional_browser_args("--disable-gpu --renderer-process-limit=1")
                };
                let window = builder.build()?;
                // The Dock lives until process exit. Resolve its platform handle
                // once on the main thread, never while a stage lock is held.
                if window.label() == "dock" {
                    a.state::<Engine>()
                        .dock_handle
                        .store(window.hwnd()?.0 as isize, Release);
                }
            }
            metric(a, "probe_only", if native::isolated() { 1. } else { 0. });
            ui::material(a);
            ui::tray(a)?;
            desktop::start(a.clone());
            shelf::start(a.clone());
            events::start(a.clone());
            if !recovering && settings_for(a).launcher {
                index(a);
            }

            Ok(())
        })
        .on_window_event(|w, event| match event {
            tauri::WindowEvent::CloseRequested { api, .. } => {
                api.prevent_close();
                ui::hide(w.app_handle());
            }
            tauri::WindowEvent::ScaleFactorChanged { .. } => events::refresh(),
            tauri::WindowEvent::Focused(false) if w.label() == "main" => {
                let a = w.app_handle().clone();
                std::thread::spawn(move || {
                    std::thread::sleep(std::time::Duration::from_millis(100));
                    let st = a.state::<Engine>();
                    let close = {
                        let p = st.panel.lock().unwrap();
                        p.visible && matches!(p.route.page.as_str(), "launcher" | "menu")
                    };
                    if close && !native::own(native::handle(native::foreground())) {
                        ui::hide(&a)
                    }
                });
            }
            _ => {}
        })
        .build(tauri::generate_context!())?
        .run(|a, event| {
            if let tauri::RunEvent::Exit = event {
                a.state::<Engine>().paused.store(true, Release);
                flight::cancel();
                desktop::hide();
                we::exit(a);
                if a.state::<Engine>().stage.lock().unwrap().active != 0 {
                    let _ = stage::end(a, false);
                }
                a.state::<Engine>().store.lock().unwrap().finish();
            }
        });
    Ok(())
}
fn main() {
    if let Err(e) = run() {
        use windows::{
            Win32::UI::WindowsAndMessaging::*,
            core::{HSTRING, w},
        };
        unsafe {
            let _ = MessageBoxW(
                None,
                &HSTRING::from(format!("启动失败\n{e}")),
                w!("Aether Desktop"),
                MB_ICONERROR,
            );
        }
    }
}
