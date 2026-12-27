use crate::{Engine, events, model::*, native, notify, settings_for};
use serde::Serialize;
use std::{collections::HashMap, sync::atomic::Ordering::*, time::Instant};
use tauri::{
    AppHandle, Emitter, Manager,
    menu::{Menu, MenuItem, PredefinedMenuItem},
    tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent},
};
use windows::Win32::{Foundation::HWND, UI::WindowsAndMessaging::*};

#[derive(Default, Clone, Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Group {
    pub app: App,
    pub count: usize,
    pub active: bool,
    pub pinned: bool,
}
#[derive(Default, Clone, Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Dock {
    pub groups: Vec<Group>,
    pub collapsed: bool,
    pub hidden: bool,
    pub rect: Rect,
    pub screens: Vec<Screen>,
}
#[derive(Default, Clone, Serialize)]
pub struct Page {
    pub page: String,
    pub path: String,
    pub seq: u64,
}
#[derive(Default)]
pub struct Panel {
    pub route: Page,
    pub start: Option<Instant>,
    pub visible: bool,
    pub ready: bool,
    pub measured: bool,
    pub pending: Option<String>,
    pub editing: bool,
    pub sleeping: bool,
    pub stage_dirty: bool,
}

pub fn hwnd(app: &AppHandle, label: &str) -> Option<HWND> {
    app.get_webview_window(label)?.hwnd().ok()
}
pub fn dark(s: &Settings) -> bool {
    s.theme == "dark"
        || (s.theme == "system"
            && winreg::RegKey::predef(winreg::enums::HKEY_CURRENT_USER)
                .open_subkey(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize")
                .and_then(|k| k.get_value::<u32, _>("AppsUseLightTheme"))
                .unwrap_or(1)
                == 0)
}
pub fn material(a: &AppHandle) {
    let theme = dark(&settings_for(a));
    for label in ["dock", "main"] {
        if let Some(h) = hwnd(a, label) {
            unsafe {
                let style = GetWindowLongPtrW(h, GWL_STYLE);
                let remove = (WS_SYSMENU.0 | WS_MINIMIZEBOX.0 | WS_MAXIMIZEBOX.0) as isize;
                if style & remove != 0 {
                    SetWindowLongPtrW(h, GWL_STYLE, style & !remove);
                    let _ = SetWindowPos(
                        h,
                        None,
                        0,
                        0,
                        0,
                        0,
                        SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
                    );
                }
            }
            let ok = native::backdrop(h, theme);
            crate::metric(a, &format!("backdrop_{label}"), ok as f64);
            if label == "dock" {
                unsafe {
                    let style = GetWindowLongPtrW(h, GWL_EXSTYLE);
                    SetWindowLongPtrW(
                        h,
                        GWL_EXSTYLE,
                        style | (WS_EX_NOACTIVATE.0 | WS_EX_TOOLWINDOW.0) as isize,
                    );
                }
            }
        }
    }
}
// The launcher stays warm. Lower the WebView memory target only after
// six seconds of inactivity, using a single resettable timer.
pub fn memory(a: &AppHandle, low: bool) {
    use webview2_com::Microsoft::Web::WebView2::Win32::{
        COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_LOW as LOW,
        COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_NORMAL as NORMAL, ICoreWebView2_19,
    };
    use windows::core::Interface;
    let Some(web) = a.get_webview_window("main") else {
        return;
    };
    let app = a.clone();
    let Ok(h) = web.hwnd() else { return };
    let handle = h.0 as isize;
    let _ = web.with_webview(move |view| {
        let st = app.state::<Engine>();
        {
            let mut p = st.panel.lock().unwrap();
            if p.sleeping == low || (low && (p.visible || !p.route.page.is_empty() || !p.ready)) {
                return;
            }
            if low && st.busy.load(Acquire) {
                events::schedule_trim();
                return;
            }
            p.sleeping = low;
        }
        unsafe {
            use windows::Win32::Foundation::RECT;
            let controller = view.controller();
            let Ok(core) = controller.CoreWebView2() else {
                return;
            };
            if low {
                let _ = controller.SetIsVisible(false);
                let _ = controller.SetBounds(RECT {
                    left: 0,
                    top: 0,
                    right: 2,
                    bottom: 2,
                });
            } else {
                let mut r = RECT::default();
                if GetClientRect(native::handle(handle), &mut r).is_ok() {
                    let _ = controller.SetBounds(r);
                }
                let _ = controller.SetIsVisible(true);
            }
            if let Ok(api) = core.cast::<ICoreWebView2_19>() {
                let _ = api.SetMemoryUsageTargetLevel(if low { LOW } else { NORMAL });
                if low {
                    let done = webview2_com::TrySuspendCompletedHandler::create(Box::new(
                        move |result, suspended| {
                            crate::metric(
                                &app,
                                "webview_suspended",
                                u8::from(result.is_ok() && suspended) as f64,
                            );
                            Ok(())
                        },
                    ));
                    let _ = api.TrySuspend(&done);
                } else {
                    let _ = api.Resume();
                }
            }
        }
    });
}
pub fn hotkey(a: &AppHandle, id: usize, start: Instant) {
    if id == 3 {
        a.exit(0);
        return;
    }
    if id != 0 && editing(a) {
        return;
    }
    if (41..=104).contains(&id) {
        let st = a.state::<Engine>();
        let bound = st.keys.lock().unwrap().direct.get(id - 41).cloned();
        if let Some(space) = bound
            && !st.paused.load(Acquire)
            && settings_for(a).workspace
            && !st.busy.load(Acquire)
        {
            crate::metric(a, "direct_switch", 1.);
            memory(a, false);
            let ready = {
                let mut panel = st.panel.lock().unwrap();
                if !panel.ready {
                    panel.pending = Some(space.clone());
                }
                panel.ready
            };
            if ready {
                let _ = a.emit_to("main", "switch-space", &space);
            }
        }
        return;
    }
    let page = match id {
        1 => "launcher",
        2 => "spaces",
        _ => "settings",
    };
    let st = a.state::<Engine>();
    let same = {
        let p = st.panel.lock().unwrap();
        p.visible && p.route.page == page
    };
    if same && id != 0 {
        hide(a)
    } else {
        open(a, page, "", Some(start))
    }
}
fn editing(a: &AppHandle) -> bool {
    let guarded = a.state::<Engine>().panel.lock().unwrap().editing;
    if guarded {
        let _ = a.emit_to("main", "editor-leave", ());
    }
    guarded
}
pub fn open(a: &AppHandle, page: &str, path: &str, start: Option<Instant>) {
    if editing(a) {
        return;
    }
    let st = a.state::<Engine>();
    let s = settings_for(a);
    let enabled = match page {
        "launcher" => s.launcher,
        "spaces" | "restore" => s.workspace,
        "menu" => s.dock,
        "settings" => true,
        _ => false,
    };
    let page = if !enabled || st.paused.load(Acquire) {
        "settings"
    } else {
        page
    };
    let (route, ready) = {
        let mut p = st.panel.lock().unwrap();
        let measured = page == "launcher" && start.is_some();
        p.start = Some(start.unwrap_or_else(Instant::now));
        p.measured = measured;
        p.route = Page {
            page: page.into(),
            path: path.into(),
            seq: p.route.seq + 1,
        };
        (p.route.clone(), p.ready)
    };
    crate::metric(a, "open_seq", route.seq as f64);
    if ready {
        memory(a, false);
        let stage_dirty = std::mem::take(&mut st.panel.lock().unwrap().stage_dirty);
        if stage_dirty {
            let _ = a.emit_to("main", "stage-state", crate::stage::snapshot(&st));
        }
        let _ = a.emit_to("main", "page", route);
    }
}
pub fn show(a: &AppHandle, seq: u64, height: i32) -> Result<(), String> {
    let st = a.state::<Engine>();
    let (route, begin, measure) = {
        let mut p = st.panel.lock().unwrap();
        if p.route.seq != seq || p.route.page.is_empty() {
            return Ok(());
        }
        p.visible = true;
        (p.route.clone(), p.start, p.measured)
    };
    let Some(monitor) = native::at_cursor() else {
        return Err("未识别显示器".into());
    };
    let area = monitor.work;
    let scale = |n: i32| ((n as f64) * monitor.dpi as f64 / 96.).round() as i32;
    let (w, h) = match route.page.as_str() {
        "launcher" => (684, 472),
        "menu" => (310, height.clamp(120, 520)),
        _ => (912, 652),
    };
    let handle = hwnd(a, "main").ok_or("主窗口不可用")?;
    let mut outer = windows::Win32::Foundation::RECT::default();
    let mut client = outer;
    unsafe {
        let _ = GetWindowRect(handle, &mut outer);
        let _ = GetClientRect(handle, &mut client);
    }
    let dw = (outer.right - outer.left - client.right).clamp(0, 64);
    let dh = (outer.bottom - outer.top - client.bottom).clamp(0, 64);
    let w = (scale(w) + dw).min(area.w - scale(24));
    let h = (scale(h) + dh).min(area.h - scale(24));
    let (x, y) = if route.page == "menu" {
        let dock = st.dock.lock().unwrap().rect.clone();
        let pt = native::point();
        (
            (pt.x - w / 2).clamp(area.x + 4, area.x + area.w - w - 4),
            (dock.y - h - scale(8)).max(area.y + 4),
        )
    } else {
        (
            area.x + (area.w - w) / 2,
            area.y + (area.h - h) * if route.page == "launcher" { 36 } else { 50 } / 100,
        )
    };
    if settings_for(a).frost && !crate::eco(a) && !unsafe { IsWindowVisible(handle).as_bool() } {
        let _ = a.emit_to("main", "frost", crate::glass::frost(&Rect { x, y, w, h }));
    }
    unsafe {
        SetWindowPos(handle, Some(HWND_TOPMOST), x, y, w, h, SWP_SHOWWINDOW)
            .map_err(|e| e.to_string())?;
        if GetForegroundWindow() != handle {
            let _ = SetForegroundWindow(handle);
        }
    }
    if let Some(win) = a.get_webview_window("main") {
        if unsafe { GetForegroundWindow() } != handle {
            let _ = win.set_focus();
        }
        // React can retain DOM focus while UI Automation has transferred
        // keyboard focus to another child of the previous WebView page.
        let _ = win.with_webview(|view| unsafe {
            use webview2_com::Microsoft::Web::WebView2::Win32::COREWEBVIEW2_MOVE_FOCUS_REASON_PROGRAMMATIC;
            let _ = view.controller().MoveFocus(COREWEBVIEW2_MOVE_FOCUS_REASON_PROGRAMMATIC);
        });
    }
    if let Some(t) = begin.filter(|_| measure) {
        crate::metric(a, "hot_show_ms", t.elapsed().as_secs_f64() * 1000.);
    }
    Ok(())
}
pub fn hide(a: &AppHandle) {
    if editing(a) {
        return;
    }
    let st = a.state::<Engine>();
    {
        let mut p = st.panel.lock().unwrap();
        p.visible = false;
        p.route.page.clear();
        p.measured = false;
    }
    if let Some(h) = hwnd(a, "main") {
        // Preserve the selected group across a settings-panel dismissal.
        // Never steal focus back after an external application took it.
        let owned = native::foreground() == h.0 as isize;
        if owned && settings_for(a).stage_desktop {
            crate::stage::return_to_front(a);
        }
        unsafe {
            let _ = ShowWindow(h, SW_HIDE);
        }
    }
    let _ = a.emit_to("main", "hidden", ());
    st.peek.store(false, Release);
    events::refresh();
    events::schedule_trim();
}
fn group(p: &Profile, live: &[Window], active: isize, previous: &[Group]) -> Vec<Group> {
    let mut groups: Vec<Group> = p
        .pins
        .iter()
        .map(|app| Group {
            app: app.clone(),
            pinned: true,
            ..Default::default()
        })
        .collect();
    let mut index: HashMap<_, _> = groups
        .iter()
        .enumerate()
        .map(|(i, g)| (g.app.path.to_lowercase(), i))
        .collect();
    for w in live {
        let i = *index.entry(w.app.path.to_lowercase()).or_insert_with(|| {
            groups.push(Group {
                app: w.app.clone(),
                ..Default::default()
            });
            groups.len() - 1
        });
        groups[i].count += 1;
        groups[i].active |= w.hwnd == active;
    }
    groups[p.pins.len()..].sort_by_key(|g| {
        previous
            .iter()
            .position(|v| v.app.path == g.app.path)
            .unwrap_or(usize::MAX)
    });
    groups
}
fn dock_rect(m: &Screen, s: &Settings, count: usize, small: bool) -> Rect {
    let scale = |n: i32| ((n as f64) * m.dpi as f64 / 96.).round() as i32;
    let area = &m.work;
    let slot = s.size as i32 + 14;
    let width = if small {
        scale(112)
    } else {
        scale(20 + slot * (count as i32 + 3) + 18)
    }
    .min((area.w - scale(28)).max(1));
    let h = scale(if small { 6 } else { s.size as i32 + 24 });
    let x = area.x + (area.w - width) / 2 + (area.w - width - scale(16)) * s.offset / 200;
    let y = area.y + area.h - h - scale(s.margin as i32);
    Rect { x, y, w: width, h }
}
// Destroy events also arrive for unrelated controls. Only known top-level
// handles can change the current group list when they disappear.
static TRACKED: std::sync::LazyLock<std::sync::RwLock<std::collections::HashSet<isize>>> =
    std::sync::LazyLock::new(Default::default);
pub fn tracked(h: isize) -> bool {
    TRACKED
        .try_read()
        .map(|known| known.contains(&h))
        .unwrap_or(true)
}
pub fn refresh(a: &AppHandle, full: bool) {
    let state = a.state::<Engine>();
    crate::metric(a, "native_refresh", 1.);
    if !state.dock_ready.load(Acquire) {
        return;
    }
    let p = {
        let store = state.store.lock().unwrap();
        Profile {
            settings: store.profile.settings.clone(),
            pins: store.profile.pins.clone(),
            spaces: vec![],
        }
    };
    let settings = &p.settings;
    let old = state.dock.lock().unwrap().clone();
    let mut d = Dock {
        screens: native::screens(),
        ..Default::default()
    };
    let Some(m) = d
        .screens
        .iter()
        .find(|s| {
            s.id == settings.monitor || (!s.device.is_empty() && s.device == settings.monitor)
        })
        .or_else(|| d.screens.iter().find(|s| s.primary))
        .or_else(|| d.screens.first())
    else {
        return;
    };
    let fg = native::foreground();
    let h = native::handle(fg);
    if fg != 0 && !native::own(h) {
        state.last_fg.store(fg, Release);
    }
    let active = state.last_fg.load(Acquire);
    d.hidden = !settings.dock || state.paused.load(Acquire) || state.quiet.load(Acquire);
    let mut front = None;
    if active != 0 {
        front = native::foreground_rect(native::handle(active));
    }
    let fullscreen =
        (settings.stage && settings.stage_desktop && crate::stage::group_fullscreen(&state, m))
            || front.as_ref().is_some_and(|r| {
                let b = &m.bounds;
                r.x <= b.x && r.y <= b.y && r.x + r.w >= b.x + b.w && r.y + r.h >= b.y + b.h
            });
    d.hidden |= fullscreen;
    let stage = settings.stage
        && settings.workspace
        && !state.paused.load(Acquire)
        && !state.quiet.load(Acquire);
    let mut live = state.live.lock().unwrap();
    let update = full || (old.hidden && !d.hidden) || old.screens.is_empty();
    if update && (!d.hidden || stage) {
        *live = native::windows();
        *TRACKED.write().unwrap_or_else(|e| e.into_inner()) = live.iter().map(|w| w.hwnd).collect();
        crate::metric(a, "dock_enumerate", 1.);
    }
    crate::stage::sync(
        a,
        &live,
        (m, &d.screens),
        active,
        settings,
        fullscreen,
        update,
    );
    if !d.hidden {
        if update {
            d.groups = group(&p, &live, active, &old.groups);
        } else {
            d.groups = old.groups.clone();
        }
        let mut monitor = m.clone();
        if stage && settings.stage_desktop && !fullscreen {
            monitor.work = monitor.bounds.clone();
        }
        d.rect = dock_rect(&monitor, settings, d.groups.len(), false);
        let overlap = front.is_some_and(|f| {
            f.x < d.rect.x + d.rect.w
                && f.x + f.w > d.rect.x
                && f.y < d.rect.y + d.rect.h
                && f.y + f.h > d.rect.y
        });
        let menu = state.panel.lock().unwrap().route.page == "menu";
        d.collapsed = !menu
            && !state.peek.load(Acquire)
            && (settings.hide == "always" || (settings.hide == "smart" && overlap));
        if d.collapsed {
            d.rect = dock_rect(&monitor, settings, d.groups.len(), true)
        }
    } else {
        d.groups = old.groups.clone();
        d.rect = old.rect.clone();
    }
    drop(live);
    if d == old {
        return;
    }
    crate::metric(a, "dock_update", 1.);
    let Some(handle) = hwnd(a, "dock") else {
        return;
    };
    if d.hidden {
        state.peek.store(false, Release);
        unsafe {
            let _ = ShowWindowAsync(handle, SW_HIDE);
        }
    } else if d.rect != old.rect || old.hidden {
        let r = &d.rect;
        if settings.frost
            && !settings.eco
            && !d.collapsed
            && (old.hidden || old.collapsed || old.rect.w == 0)
        {
            let _ = a.emit_to("dock", "frost", crate::glass::frost(r));
        }
        unsafe {
            let _ = SetWindowPos(
                handle,
                Some(HWND_TOPMOST),
                r.x,
                r.y,
                r.w,
                r.h,
                SWP_NOACTIVATE | SWP_SHOWWINDOW,
            );
        }
    }
    if d.screens != old.screens && !old.screens.is_empty() {
        let _ = a.emit_to("main", "displays", &d.screens);
        let p = state.panel.lock().unwrap();
        if p.visible {
            let seq = p.route.seq;
            drop(p);
            let _ = show(a, seq, 280);
        }
    }
    *state.dock.lock().unwrap() = d.clone();
    let _ = a.emit_to("dock", "desktop", &d);
}
pub fn tray(a: &AppHandle) -> tauri::Result<()> {
    let entry = |id: &str, title: &str| MenuItem::with_id(a, id, title, true, None::<&str>);
    let launcher = entry("launcher", "超级启动器")?;
    let spaces = entry("spaces", "工作空间")?;
    let settings = entry("settings", "设置")?;
    let stage = entry("stage", "台前调度")?;
    let desktop = entry("desktop", "返回 Aether 桌面")?;
    let pause = entry("pause", "暂停 / 恢复增强功能")?;
    let quiet = entry("quiet", "退出专注模式")?;
    let exit = entry("exit", "完全退出")?;
    let sep = PredefinedMenuItem::separator(a)?;
    let sep2 = PredefinedMenuItem::separator(a)?;
    let menu = Menu::with_items(
        a,
        &[
            &desktop, &launcher, &spaces, &stage, &settings, &sep, &pause, &quiet, &sep2, &exit,
        ],
    )?;
    a.manage(TrayCommands {
        pause,
        quiet,
        launcher,
        spaces,
    });
    TrayIconBuilder::with_id("main")
        .icon(a.default_window_icon().unwrap().clone())
        .tooltip("Aether Desktop")
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(|a, event| match event.id.as_ref() {
            "exit" => a.exit(0),
            "pause" => {
                let st = a.state::<Engine>();
                crate::pause(a, !st.paused.load(Acquire));
            }
            "quiet" => {
                a.state::<Engine>().quiet.store(false, Release);
                events::rebind();
                notify(a);
            }
            "desktop" => {
                if crate::return_to_desktop(a).is_err() {
                    open(a, "settings", "stage", None)
                }
            }
            "stage" => open(a, "settings", "stage", None),
            page => open(a, page, "", None),
        })
        .on_tray_icon_event(|tray, e| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = e
            {
                open(tray.app_handle(), "settings", "", None);
            }
        })
        .build(a)?;
    update_tray(a);
    Ok(())
}
struct TrayCommands {
    pause: MenuItem<tauri::Wry>,
    quiet: MenuItem<tauri::Wry>,
    launcher: MenuItem<tauri::Wry>,
    spaces: MenuItem<tauri::Wry>,
}
pub fn update_tray(a: &AppHandle) {
    let Some(t) = a.try_state::<TrayCommands>() else {
        return;
    };
    let (s, paused, _) = crate::watch_flags(a);
    let quiet = a.state::<Engine>().quiet.load(Acquire);
    let _ = t.pause.set_text(if paused {
        "恢复桌面增强"
    } else {
        "暂停桌面增强"
    });
    let _ = t.quiet.set_enabled(quiet);
    let _ = t.launcher.set_enabled(!paused && s.launcher);
    let _ = t.spaces.set_enabled(!paused && s.workspace);
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn fits_taskbar() {
        let m = Screen {
            dpi: 168,
            work: Rect {
                x: -2560,
                y: 0,
                w: 2560,
                h: 1516,
            },
            ..Default::default()
        };
        for n in [0, 5, 128] {
            for offset in [-100, 0, 100] {
                let s = Settings {
                    offset,
                    ..Settings::default()
                };
                let r = dock_rect(&m, &s, n, false);
                assert!(r.x >= -2560 && r.x + r.w <= 0 && r.y + r.h < 1516);
            }
        }
    }
}
