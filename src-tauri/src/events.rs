//! A Win32 message pump owns hotkeys and out-of-context hooks. The hook never
//! enumerates windows, waits for the WebView, or queues a backlog of positions.
use crate::{model::Settings, native};
use serde::Serialize;
use std::{
    sync::{
        OnceLock,
        atomic::{AtomicBool, AtomicIsize, AtomicU32, Ordering::*},
        mpsc::{SyncSender, sync_channel},
    },
    thread,
    time::{Duration, Instant},
};
use windows::{
    Win32::{
        Foundation::*,
        System::{LibraryLoader::GetModuleHandleW, Threading::*},
        UI::{Accessibility::*, Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
    },
    core::w,
};
static WAKE: OnceLock<SyncSender<()>> = OnceLock::new();
static MOVING: AtomicIsize = AtomicIsize::new(0);
pub fn moving(hwnd: isize) -> bool {
    MOVING.load(Acquire) == hwnd
}
static DETACH: AtomicIsize = AtomicIsize::new(0);
static THREAD: AtomicU32 = AtomicU32::new(0);
static URGENT: AtomicBool = AtomicBool::new(false);
static DIRTY: AtomicBool = AtomicBool::new(true);
static WATCH: AtomicBool = AtomicBool::new(true);
static TASKBAR: AtomicU32 = AtomicU32::new(0);
const REBIND: u32 = WM_APP + 17;
const REOPEN: u32 = WM_APP + 18;
const TRIM: u32 = WM_APP + 19;
const MENU_CHANGED: u32 = WM_APP + 20;
const DEFER_INDEX: u32 = WM_APP + 21;
const REATTACH: u32 = WM_APP + 22;
fn watch_menu(h: HWND) -> Vec<u32> {
    use windows::Win32::{System::Com::CoTaskMemFree, UI::Shell::*};
    let mut ids = Vec::new();
    for guid in [FOLDERID_StartMenu, FOLDERID_CommonStartMenu] {
        unsafe {
            if let Ok(pidl) = SHGetKnownFolderIDList(&guid, 0, None) {
                let item = SHChangeNotifyEntry {
                    pidl,
                    fRecursive: true.into(),
                };
                let flags = SHCNRF_ShellLevel
                    | SHCNRF_InterruptLevel
                    | SHCNRF_RecursiveInterrupt
                    | SHCNRF_NewDelivery;
                let token = SHChangeNotifyRegister(
                    h,
                    flags,
                    SHCNE_DISKEVENTS.0 as i32,
                    MENU_CHANGED,
                    1,
                    &item,
                );
                CoTaskMemFree(Some(pidl.cast()));
                if token != 0 {
                    ids.push(token)
                }
            }
        }
    }
    ids
}
pub fn schedule_trim() {
    let id = THREAD.load(Acquire);
    if id != 0 {
        unsafe {
            let _ = PostThreadMessageW(id, TRIM, WPARAM(0), LPARAM(0));
        }
    }
}
const CLASS: windows::core::PCWSTR = w!("AetherDesktop.Events.0.1");
pub const EXIT_KEY: &str = "Ctrl+Alt+Shift+Q";
#[derive(Clone, Serialize, Default, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Keys {
    pub launcher: String,
    pub switch: String,
    pub emergency: bool,
    pub problems: Vec<String>,
    pub direct: Vec<String>,
}
pub fn key(s: &str) -> Result<(HOT_KEY_MODIFIERS, u32), String> {
    let mut parts = s.split('+').collect::<Vec<_>>();
    let last = parts.pop().unwrap_or("");
    let code = match last {
        "Space" => 32,
        c if c.len() == 1 && c.as_bytes()[0].is_ascii_alphanumeric() => {
            c.as_bytes()[0].to_ascii_uppercase() as u32
        }
        _ => return Err("主键请选择空格、英文字母或数字".into()),
    };
    let mut flags = MOD_NOREPEAT;
    for part in parts {
        let bit = match part {
            "Alt" => MOD_ALT,
            "Ctrl" => MOD_CONTROL,
            "Shift" => MOD_SHIFT,
            "Win" => MOD_WIN,
            _ => return Err("无效修饰键".into()),
        };
        if flags.contains(bit) {
            return Err("修饰键重复".into());
        }
        flags |= bit;
    }
    if flags.0 & (MOD_CONTROL | MOD_ALT | MOD_WIN).0 == 0 {
        return Err("请至少添加 Ctrl、Alt 或 Win".into());
    }
    Ok((flags, code))
}
pub fn validate(s: &Settings) -> Result<(), String> {
    let mut seen = vec![key(EXIT_KEY)?];
    for text in [&s.hotkey, &s.fallback, &s.switch_key] {
        let k = key(text)?;
        if seen.contains(&k) {
            return Err("不能重复设置快捷键或占用紧急退出键".into());
        }
        seen.push(k)
    }
    Ok(())
}
fn register(id: i32, text: &str) -> bool {
    key(text).is_ok_and(|(mods, vk)| unsafe { RegisterHotKey(None, id, mods, vk).is_ok() })
}
fn bind(s: &Settings, paused: bool, spaces: &[crate::model::Space]) -> Keys {
    for i in (1..=3).chain(41..=104) {
        unsafe {
            let _ = UnregisterHotKey(None, i);
        }
    }
    let mut k = Keys {
        emergency: register(3, EXIT_KEY),
        ..Default::default()
    };
    if !k.emergency {
        k.problems
            .push(format!("紧急退出 {EXIT_KEY} 被占用，请用托盘退出"))
    }
    if paused {
        return k;
    }
    if s.launcher {
        if register(1, &s.hotkey) {
            k.launcher = s.hotkey.clone()
        } else {
            k.problems.push(format!("{} 已被占用", s.hotkey));
            if register(1, &s.fallback) {
                k.launcher = s.fallback.clone()
            } else {
                k.problems
                    .push(format!("{} 也被占用，可从 Dock 或托盘打开", s.fallback))
            }
        }
    }
    if s.workspace {
        for space in spaces {
            let Some(seq) = space.binding() else { continue };
            if register(41 + k.direct.len() as i32, &seq) {
                k.direct.push(space.id.clone())
            } else {
                k.problems
                    .push(format!("「{}」的 {seq} 已被占用", space.name))
            }
        }
        if register(2, &s.switch_key) {
            k.switch = s.switch_key.clone()
        } else {
            k.problems.push(format!("{} 已被占用", s.switch_key))
        }
    }
    k
}
pub fn refresh() {
    DIRTY.store(true, Release);
    geometry();
}
pub fn immediate() {
    URGENT.store(true, Release);
    refresh()
}
pub fn geometry() {
    if let Some(tx) = WAKE.get() {
        let _ = tx.try_send(());
    }
}
pub fn rebind() {
    let id = THREAD.load(Acquire);
    if id != 0 {
        unsafe {
            let _ = PostThreadMessageW(id, REBIND, WPARAM(0), LPARAM(0));
        }
    }
}
pub fn running() -> bool {
    unsafe {
        let Ok(lock) = CreateMutexW(None, false, w!("Local\\AetherDesktop.Single.0.1")) else {
            return false;
        };
        if GetLastError() == ERROR_ALREADY_EXISTS {
            let _ = CloseHandle(lock);
            if let Ok(h) = FindWindowW(CLASS, None) {
                let _ = PostMessageW(Some(h), REOPEN, WPARAM(0), LPARAM(0));
            }
            return true;
        }
        // The OS releases the process-lifetime singleton handle on exit.
        false
    }
}
unsafe extern "system" fn proc(h: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    if matches!(
        msg,
        WM_SETTINGCHANGE | WM_POWERBROADCAST | WM_DISPLAYCHANGE | WM_DPICHANGED
    ) || (msg != 0 && msg == TASKBAR.load(Relaxed))
    {
        refresh();
    }
    if matches!(
        msg,
        WM_DISPLAYCHANGE | WM_DEVICECHANGE | WM_POWERBROADCAST | WM_DPICHANGED
    ) || (msg != 0 && msg == TASKBAR.load(Relaxed))
    {
        unsafe {
            let _ = PostThreadMessageW(GetCurrentThreadId(), REATTACH, WPARAM(0), LPARAM(0));
        }
    }
    if msg == MENU_CHANGED {
        use windows::Win32::UI::Shell::{SHChangeNotification_Lock, SHChangeNotification_Unlock};
        unsafe {
            let mut list = std::ptr::null_mut();
            let mut event = 0;
            let guard = SHChangeNotification_Lock(
                HANDLE(w.0 as _),
                l.0 as _,
                Some(&mut list),
                Some(&mut event),
            );
            if !guard.is_invalid() {
                let _ = SHChangeNotification_Unlock(guard);
                let _ = PostThreadMessageW(GetCurrentThreadId(), DEFER_INDEX, WPARAM(0), LPARAM(0));
            }
        }
        return LRESULT(0);
    }
    if msg == REOPEN {
        unsafe {
            let _ = PostThreadMessageW(GetCurrentThreadId(), REOPEN, w, l);
        }
        return LRESULT(0);
    }
    unsafe { DefWindowProcW(h, msg, w, l) }
}
unsafe extern "system" fn event(
    _: HWINEVENTHOOK,
    kind: u32,
    h: HWND,
    obj: i32,
    child: i32,
    _: u32,
    _: u32,
) {
    if obj != 0 || child != 0 || !WATCH.load(Relaxed) {
        return;
    }
    if kind == EVENT_SYSTEM_MOVESIZESTART {
        MOVING.store(h.0 as isize, Release);
    }
    if kind == EVENT_SYSTEM_MOVESIZEEND {
        MOVING.store(0, Release);
        if h.0 as isize == native::foreground() {
            DETACH.store(h.0 as isize, Release);
        }
    }
    if kind == EVENT_OBJECT_LOCATIONCHANGE {
        // Maximizing a managed window programmatically need not grant it
        // foreground ownership. Re-evaluate only known top-level identities.
        if h.0 as isize == native::foreground() || crate::ui::tracked(h.0 as isize) {
            geometry();
        }
        return;
    }
    if kind == EVENT_OBJECT_DESTROY {
        crate::we::destroyed(h);
    }
    if kind == EVENT_OBJECT_DESTROY && !crate::ui::tracked(h.0 as isize) {
        return;
    }
    if kind >= EVENT_OBJECT_CREATE
        && kind != EVENT_OBJECT_DESTROY
        && unsafe { GetAncestor(h, GA_ROOT) } != h
    {
        return;
    }
    refresh()
}
pub fn start(app: tauri::AppHandle) {
    let (tx, rx) = sync_channel(1);
    let _ = WAKE.set(tx);
    let a = app.clone();
    thread::spawn(move || {
        while rx.recv().is_ok() {
            let eco = crate::eco(&a);
            let delay = if eco { 170 } else { 48 };
            let until = Instant::now() + Duration::from_millis(delay);
            // An explicit stage switch should not wait behind a title or mouse event.
            if !eco && URGENT.swap(false, AcqRel) {
                thread::sleep(Duration::from_millis(4));
            } else {
                while let Some(left) = until.checked_duration_since(Instant::now()) {
                    if rx.recv_timeout(left).is_err() || (URGENT.swap(false, AcqRel) && !eco) {
                        break;
                    }
                }
            }
            let _ = rx.try_recv();
            let moved = DETACH.swap(0, AcqRel);
            if moved != 0 {
                crate::stage::detach_at_edge(&a, moved);
            }
            crate::ui::refresh(&a, DIRTY.swap(false, AcqRel));
        }
    });
    thread::spawn(move || {
        crate::shell::in_sta(|| unsafe {
            let instance = GetModuleHandleW(None).unwrap_or_default();
            let wc = WNDCLASSW {
                lpfnWndProc: Some(proc),
                hInstance: instance.into(),
                lpszClassName: CLASS,
                ..Default::default()
            };
            RegisterClassW(&wc);
            let observer = CreateWindowExW(
                WS_EX_TOOLWINDOW,
                CLASS,
                w!(""),
                WS_POPUP,
                0,
                0,
                0,
                0,
                None,
                None,
                Some(instance.into()),
                None,
            );
            TASKBAR.store(RegisterWindowMessageW(w!("TaskbarCreated")), Release);
            THREAD.store(GetCurrentThreadId(), Release);
            let mut hooks = Vec::new();
            let mut msg = MSG::default();
            let mut last_keys = None;
            let mut timer = 0usize;
            let mut shell_timer = 0usize;
            let mut reconnect = 0usize;
            let mut folders: Vec<u32> = Vec::new();
            rebind();
            schedule_trim();
            while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
                match msg.message {
                    REATTACH => {
                        if reconnect != 0 {
                            let _ = KillTimer(None, reconnect);
                        }
                        reconnect = SetTimer(None, 0, 450, None);
                    }
                    WM_TIMER if reconnect != 0 && msg.wParam.0 == reconnect => {
                        let _ = KillTimer(None, reconnect);
                        reconnect = 0;
                        native::refresh_devices();
                        for id in folders.drain(..) {
                            let _ = windows::Win32::UI::Shell::SHChangeNotifyDeregister(id);
                        }
                        for hook in hooks.drain(..) {
                            let _ = UnhookWinEvent(hook);
                        }
                        crate::metric(&app, "environment_rebind", 1.);
                        rebind();
                    }
                    DEFER_INDEX => {
                        if shell_timer != 0 {
                            let _ = KillTimer(None, shell_timer);
                        }
                        shell_timer = SetTimer(None, 0, 2100, None);
                    }
                    WM_TIMER if shell_timer != 0 && msg.wParam.0 == shell_timer => {
                        let _ = KillTimer(None, shell_timer);
                        shell_timer = 0;
                        let (s, p, _) = crate::watch_flags(&app);
                        if s.launcher && !p {
                            crate::index(&app);
                        }
                    }
                    TRIM => {
                        if timer != 0 {
                            let _ = KillTimer(None, timer);
                        }
                        timer = SetTimer(None, 0, 6000, None);
                    }
                    WM_TIMER if timer != 0 && msg.wParam.0 == timer => {
                        let _ = KillTimer(None, timer);
                        timer = 0;
                        crate::ui::memory(&app, true);
                    }
                    REBIND => {
                        let (settings, paused, watch) = crate::watch_flags(&app);
                        if settings.launcher && !paused {
                            if folders.is_empty()
                                && let Ok(h) = observer.as_ref()
                            {
                                folders = watch_menu(*h);
                                crate::metric(&app, "menu_sources", folders.len() as f64);
                            }
                        } else {
                            for id in folders.drain(..) {
                                let _ = windows::Win32::UI::Shell::SHChangeNotifyDeregister(id);
                            }
                        }
                        WATCH.store(watch, Release);
                        if watch && hooks.is_empty() {
                            for (lo, hi) in [
                                (EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND),
                                (EVENT_SYSTEM_MOVESIZESTART, EVENT_SYSTEM_MOVESIZEEND),
                                (EVENT_SYSTEM_MINIMIZESTART, EVENT_SYSTEM_MINIMIZEEND),
                                (EVENT_OBJECT_SHOW, EVENT_OBJECT_HIDE),
                                (EVENT_OBJECT_DESTROY, EVENT_OBJECT_DESTROY),
                                (EVENT_OBJECT_LOCATIONCHANGE, EVENT_OBJECT_NAMECHANGE),
                                (EVENT_OBJECT_CLOAKED, EVENT_OBJECT_UNCLOAKED),
                            ] {
                                let hook = SetWinEventHook(
                                    lo,
                                    hi,
                                    None,
                                    Some(event),
                                    0,
                                    0,
                                    WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS,
                                );
                                if !hook.0.is_null() {
                                    hooks.push(hook);
                                }
                            }
                        } else if !watch {
                            MOVING.store(0, Release);
                            DETACH.store(0, Release);
                            for h in hooks.drain(..) {
                                let _ = UnhookWinEvent(h);
                            }
                        }
                        let keys = bind(&settings, paused, &crate::profile(&app).spaces);
                        crate::metric(&app, "registered_direct", keys.direct.len() as f64);
                        crate::metric(
                            &app,
                            "registered_emergency",
                            u8::from(keys.emergency) as f64,
                        );
                        crate::metric(
                            &app,
                            "registered_launcher",
                            if keys.launcher.is_empty() {
                                0.
                            } else if keys.launcher == settings.hotkey {
                                1.
                            } else {
                                2.
                            },
                        );
                        crate::metric(
                            &app,
                            "registered_switch",
                            u8::from(!keys.switch.is_empty()) as f64,
                        );
                        if last_keys.as_ref() != Some(&keys) {
                            last_keys = Some(keys.clone());
                            crate::keys_changed(&app, keys);
                        }
                        refresh();
                    }
                    WM_HOTKEY | REOPEN => {
                        let id = if msg.message == REOPEN {
                            0
                        } else {
                            msg.wParam.0
                        };
                        crate::ui::hotkey(&app, id, Instant::now());
                    }
                    _ => {
                        let _ = TranslateMessage(&msg);
                        DispatchMessageW(&msg);
                    }
                }
            }
        })
    });
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn parse() {
        assert_eq!(key("Alt+Space").unwrap().1, 32);
        assert!(key("Shift+P").is_err());
        assert!(key("Ctrl+Ctrl+A").is_err());
        assert!(key("Ctrl+Alt+Q").is_ok());
    }
    #[test]
    fn reserved() {
        let s = Settings {
            hotkey: "Shift+Ctrl+Alt+Q".into(),
            ..Default::default()
        };
        assert!(validate(&s).is_err());
    }
}
