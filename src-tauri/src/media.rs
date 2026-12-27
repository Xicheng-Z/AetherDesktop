//! Private, local-only wallpaper selection. The renderer receives an opaque
//! revision, not an arbitrary filesystem path. Media playback is demand-driven.
use crate::{
    Engine, Res, desktop, media_stream, metric,
    model::Rect,
    native, shell,
    wall_library::{self, Entry},
    we,
};
use serde::{Deserialize, Serialize};
use std::{
    path::{Path, PathBuf},
    sync::atomic::{AtomicIsize, Ordering::*},
    time::Duration,
};
use tauri::{
    AppHandle, Manager, WebviewUrl, WebviewWindow, WebviewWindowBuilder,
    http::{Request, Response},
};
use windows::Win32::{Foundation::HWND, UI::WindowsAndMessaging::*};

static SOURCE: AtomicIsize = AtomicIsize::new(0);
pub fn source() -> Option<HWND> {
    if let Some(h) = we::source() {
        return Some(h);
    }
    let v = SOURCE.load(Acquire);
    (v != 0)
        .then(|| native::handle(v))
        .filter(|h| native::own(*h))
}
#[derive(Default, Clone, Serialize, Deserialize)]
pub struct Choice {
    pub path: PathBuf,
    #[serde(default)]
    engine: bool,
    name: String,
    source: String,
    paused: bool,
}
#[derive(Default)]
pub struct Media {
    selected: Option<Choice>,
    error: String,
    library: Vec<Entry>,
    revision: u64,
    generation: u64,
    view: Option<(Rect, u64, bool)>,
    busy: bool,
    pub upgrade: bool,
}
impl Media {
    pub fn new(mut selected: Option<Choice>) -> Self {
        // Older choices could point at a tiny square catalog preview.
        // Only a unique installed project may replace it, and it stays
        // paused until the user confirms playback. No writes on startup.
        let legacy = selected.as_ref().is_some_and(|c| {
            !c.engine && c.source == "Wallpaper Engine" && c.name.ends_with(" · 预览")
        });
        if legacy
            && let Some(c) = &mut selected
            && let Some(entry) = wall_library::original_for_preview(&c.path)
            && let Some(project) = entry.project
        {
            c.name = entry.title;
            c.path = project;
            c.engine = true;
        }
        let upgrade = legacy && selected.as_ref().is_some_and(|c| c.engine);
        // Always require a fresh user gesture before running an external project.
        if let Some(c) = selected.as_mut().filter(|c| c.engine) {
            c.paused = true;
        }
        let error = if legacy && !upgrade {
            "原项目不可用，已停止放大低清预览图，请重新选择壁纸。".into()
        } else if selected
            .as_ref()
            .is_some_and(|c| !c.engine && !valid(&c.path))
        {
            "媒体文件已移动或不可用，已显示内置背景".to_string()
        } else {
            String::new()
        };
        Self {
            selected,
            upgrade,
            error,
            revision: 1,
            ..Default::default()
        }
    }
}
pub fn project(app: &AppHandle) -> Res<(PathBuf, String)> {
    let st = app.state::<Engine>();
    let m = st.media.lock().unwrap();
    let c = m
        .selected
        .as_ref()
        .filter(|c| c.engine)
        .ok_or("请先选择引擎壁纸")?;
    Ok((c.path.clone(), c.name.clone()))
}
fn valid(path: &Path) -> bool {
    wall_library::media_kind(path).is_some()
        && wall_library::local(path).is_some_and(|info| info.is_file())
}
#[derive(Serialize)]
pub struct Info {
    kind: &'static str,
    name: String,
    source: String,
    paused: bool,
    issue: String,
    upgrade: bool,
}
#[tauri::command]
pub fn wall_info(app: AppHandle) -> Info {
    let st = app.state::<Engine>();
    let m = st.media.lock().unwrap();
    let item = m.selected.as_ref();
    Info {
        kind: item
            .and_then(|x| {
                if x.engine {
                    Some("engine")
                } else {
                    wall_library::media_kind(&x.path)
                }
            })
            .unwrap_or("builtin"),
        name: item
            .map(|x| x.name.clone())
            .unwrap_or_else(|| "极光山峦".into()),
        source: item
            .map(|x| x.source.clone())
            .unwrap_or_else(|| "内置".into()),
        paused: item.is_some_and(|x| x.paused),
        issue: m.error.clone(),
        upgrade: m.upgrade,
    }
}
#[tauri::command]
pub async fn wall_library(app: AppHandle) -> Res<Vec<Entry>> {
    let dir = app.state::<Engine>().store.lock().unwrap().dir.clone();
    let all = tauri::async_runtime::spawn_blocking(move || {
        let _ = std::fs::create_dir_all(dir.join("Wallpapers"));
        let mut entries = wall_library::scan(&dir);
        crate::wall_sync::mark_current(&dir, &mut entries);
        entries
    })
    .await
    .map_err(|e| e.to_string())?;
    metric(&app, "wall_entries", all.len() as f64);
    app.state::<Engine>().media.lock().unwrap().library = all.clone();
    Ok(all)
}
fn change(a: &AppHandle, choice: Option<Choice>) -> Res<()> {
    if let Some(c) = &choice
        && !c.engine
        && !valid(&c.path)
    {
        return Err("请使用有效的本地图片、动图或视频文件".into());
    }
    let st = a.state::<Engine>();
    st.store.lock().unwrap().save_media(choice.as_ref())?;
    {
        let mut m = st.media.lock().unwrap();
        if choice.as_ref().map(|c| &c.path) != m.selected.as_ref().map(|c| &c.path)
            || !m.error.is_empty()
        {
            m.generation = m.generation.wrapping_add(1);
        }
        m.upgrade = false;
        m.selected = choice;
        m.error.clear();
        m.revision = m.revision.wrapping_add(1);
    }
    desktop::refresh_media();
    Ok(())
}
#[tauri::command]
pub async fn wall_live(app: AppHandle, id: String) -> Res<()> {
    let entry = app
        .state::<Engine>()
        .media
        .lock()
        .unwrap()
        .library
        .iter()
        .find(|e| e.live && e.id == id)
        .cloned()
        .ok_or("请选择引擎库中的场景或网页")?;
    let c = Choice {
        path: entry.project.ok_or("无有效引擎项目")?,
        name: entry.title,
        source: entry.source,
        paused: false,
        engine: true,
    };
    check_engine(c.path.clone()).await?;
    change(&app, Some(c))
}
async fn check_engine(path: PathBuf) -> Res<()> {
    tauri::async_runtime::spawn_blocking(move || -> Res<()> {
        if !wall_library::live_project(&path) {
            return Err("项目已失效，请刷新壁纸库".into());
        }
        if !we::available() {
            return Err("请先启动 Wallpaper Engine，再选择引擎播放".into());
        }
        Ok(())
    })
    .await
    .map_err(|e| e.to_string())?
}
#[tauri::command]
pub async fn wall_choose(app: AppHandle, id: String) -> Res<()> {
    if id == "builtin" {
        return change(&app, None);
    }
    let entry = app
        .state::<Engine>()
        .media
        .lock()
        .unwrap()
        .library
        .iter()
        .find(|v| v.id == id)
        .cloned()
        .ok_or("壁纸库已更新，请重新选择")?;
    if !matches!(entry.kind.as_str(), "image" | "video" | "gif") {
        return Err("缩略图仅供浏览，请使用引擎播放原项目".into());
    }
    let path = entry.path.ok_or("此项目没有可用的图片或视频")?;
    let name = entry.title;
    change(
        &app,
        Some(Choice {
            engine: false,
            path,
            name,
            source: entry.source,
            paused: false,
        }),
    )
}
#[tauri::command]
pub async fn wall_pick(app: AppHandle) -> Res<bool> {
    let owner = crate::ui::hwnd(&app, "main").ok_or("主窗口不可用")?.0 as isize;
    let path = tauri::async_runtime::spawn_blocking(move || {
        shell::dialog(native::handle(owner), shell::Selection::Media).map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())??;
    if let Some(path) = path {
        let name = path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        change(
            &app,
            Some(Choice {
                engine: false,
                path,
                name,
                source: "本地文件".into(),
                paused: false,
            }),
        )?;
        return Ok(true);
    }
    Ok(false)
}
#[tauri::command]
pub async fn wall_pause(app: AppHandle, paused: bool) -> Res<()> {
    let mut c = app
        .state::<Engine>()
        .media
        .lock()
        .unwrap()
        .selected
        .clone()
        .ok_or("当前为内置背景")?;
    if c.engine && !paused {
        check_engine(c.path.clone()).await?;
    }
    c.paused = paused;
    change(&app, Some(c))
}
#[derive(Serialize)]
pub struct Payload {
    revision: u64,
    generation: u64,
    kind: &'static str,
    paused: bool,
}
#[tauri::command]
pub fn wall_payload(app: AppHandle, window: WebviewWindow) -> Option<Payload> {
    if window.label() != "wall" {
        return None;
    }
    let st = app.state::<Engine>();
    let m = st.media.lock().unwrap();
    let item = m.selected.as_ref()?;
    let (_, revision, eco) = m.view.as_ref()?;
    Some(Payload {
        revision: *revision,
        generation: m.generation,
        kind: wall_library::media_kind(&item.path)?,
        paused: item.paused || *eco,
    })
}
#[tauri::command]
pub fn wall_status(app: AppHandle, window: WebviewWindow, revision: u64, ok: bool) {
    if window.label() != "wall" {
        return;
    }
    let Some(hwnd) = window.hwnd().ok() else {
        return;
    };
    {
        let st = app.state::<Engine>();
        let mut m = st.media.lock().unwrap();
        if revision != m.revision
            || m.view.is_none()
            || m.selected.as_ref().is_none_or(|c| c.engine)
        {
            return;
        }
        if ok {
            m.error.clear();
            SOURCE.store(hwnd.0 as isize, Release);
        } else {
            SOURCE.store(0, Release);
            m.error = "无法解码该文件，请换用受系统支持的图片、GIF 或 H.264 视频。".into();
        }
    }
    metric(&app, "wall_loaded", u8::from(ok) as f64);
    desktop::refresh_media();
}

pub fn serve(app: &AppHandle, label: &str, request: &Request<Vec<u8>>) -> Response<Vec<u8>> {
    let st = app.state::<Engine>();
    let name = request.uri().path().trim_start_matches('/');
    let target = {
        let m = st.media.lock().unwrap();
        if let Some(id) = name.strip_prefix("thumb/").filter(|_| label == "main") {
            m.library
                .iter()
                .find(|e| e.id == id)
                .and_then(|e| e.thumb.clone())
        } else if label == "wall" && name == format!("current/{}", m.generation) {
            m.selected
                .as_ref()
                .filter(|e| !e.engine)
                .map(|e| e.path.clone())
        } else {
            None
        }
    };
    match target.filter(|p| valid(p)) {
        Some(p) => media_stream::serve(&p, request),
        None => Response::builder().status(404).body(vec![]).unwrap(),
    }
}

/// A single local renderer is used only for a non-built-in background.
/// It sits below our own visible canvas. DWM reuses it for each monitor band.
pub fn sync(a: &AppHandle, region: Option<&Rect>) {
    let st = a.state::<Engine>();
    let eco = crate::eco(a);
    {
        let mut m = st.media.lock().unwrap();
        if we::lost() && !m.busy && m.selected.as_ref().is_some_and(|c| c.engine) {
            m.error = "独立渲染窗已退出，请重新选择引擎播放".into();
        }
        let want = region
            .filter(|_| m.selected.is_some() && m.error.is_empty())
            .map(|r| (r.clone(), m.revision, eco));
        if want == m.view {
            return;
        }
        m.view = want;
        if m.view.is_none() {
            SOURCE.store(0, Release);
        }
        if m.busy {
            return;
        }
        m.busy = true;
    }
    let app = a.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<Engine>();
        loop {
            let (target, engine) = {
                let m = state.media.lock().unwrap();
                (
                    m.view.clone(),
                    m.selected.as_ref().filter(|c| c.engine).cloned(),
                )
            };
            let was_live = we::source().is_some();
            let display = target.as_ref().map(|v| &v.0);
            let live = engine
                .as_ref()
                .filter(|c| !c.paused && target.as_ref().is_some_and(|v| !v.2));
            let result = if let (Some(c), Some(bounds)) = (live, display) {
                SOURCE.store(0, Release);
                let _ = render(&app, None);
                we::open(&app, &c.path, bounds).map(|()| {
                    if crate::tune::replay(&app, &c.path).is_err() {
                        metric(&app, "wall_tune_replay_failed", 1.)
                    }
                })
            } else {
                we::close(&app);
                if engine.is_some() {
                    SOURCE.store(0, Release);
                }
                render(&app, display.filter(|_| engine.is_none()))
            };
            let mut m = state.media.lock().unwrap();
            if target != m.view {
                continue;
            }
            m.busy = false;
            let refresh = was_live || engine.is_some() || result.is_err();
            if let Err(message) = result {
                m.error = if engine.is_some() {
                    message
                } else {
                    "媒体渲染窗口不可用，已回退至内置背景".into()
                };
                SOURCE.store(0, Release);
            }
            drop(m);
            if refresh {
                desktop::refresh_media();
            }
            break;
        }
    });
}
fn render(a: &AppHandle, size: Option<&Rect>) -> Res<()> {
    let Some(r) = size else {
        if let Some(w) = a.get_webview_window("wall") {
            let _ = w.destroy();
            for _ in 0..16 {
                if a.get_webview_window("wall").is_none() {
                    break;
                }
                std::thread::sleep(Duration::from_millis(12));
            }
            metric(a, "wall_released", 1.);
        }
        return Ok(());
    };
    let w = if let Some(existing) = a.get_webview_window("wall") {
        existing
    } else {
        let st = a.state::<Engine>();
        let dir = st.store.lock().unwrap().dir.join(if st.hardware {
            "WebView2-Hardware"
        } else {
            "WebView2"
        });
        let mut builder = WebviewWindowBuilder::new(a, "wall", WebviewUrl::App("wall.html".into()))
            .title("Aether Media")
            .visible(false)
            .focused(false)
            .focusable(false)
            .decorations(false)
            .shadow(false)
            .resizable(false)
            .skip_taskbar(true)
            .disable_drag_drop_handler()
            .data_directory(dir);
        if !st.hardware {
            builder = builder.additional_browser_args("--disable-gpu --renderer-process-limit=1")
        }
        builder.build().map_err(|e| e.to_string())?
    };
    let handle = w.hwnd().map_err(|e| e.to_string())?;
    // The WebView backing surface follows the physical display bounds.
    unsafe {
        let ex = GetWindowLongPtrW(handle, GWL_EXSTYLE);
        SetWindowLongPtrW(
            handle,
            GWL_EXSTYLE,
            ex | (WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW | WS_EX_TRANSPARENT).0 as isize,
        );
        SetWindowPos(
            handle,
            Some(HWND_BOTTOM),
            r.x,
            r.y,
            r.w.max(1),
            r.h.max(1),
            SWP_NOACTIVATE | SWP_SHOWWINDOW,
        )
        .map_err(|e| e.to_string())?;
    }
    w.eval("window.refreshWall?.()").map_err(|e| e.to_string())
}

#[cfg(test)]
mod quality_tests {
    use super::*;
    #[test]
    fn local_gif_does_not_become_a_project() {
        let c = Choice {
            path: "ordinary.gif".into(),
            source: "本地文件".into(),
            name: "name · 预览".into(),
            ..Default::default()
        };
        let m = Media::new(Some(c));
        assert!(!m.upgrade && !m.selected.unwrap().engine);
    }
    #[test]
    #[ignore = "explicit read-only check of a legacy selection; no names or content logged"]
    fn legacy_selection_readonly() {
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
        let c: Choice = serde_json::from_str(&raw).unwrap();
        let media = Media::new(Some(c));
        let item = media.selected.unwrap();
        println!(
            "legacy_match={}, engine={}, paused={}, eligible={}",
            media.upgrade,
            item.engine,
            item.paused,
            wall_library::live_project(&item.path)
        );
        assert!(
            media.upgrade && item.engine && item.paused && wall_library::live_project(&item.path)
        );
    }
}
