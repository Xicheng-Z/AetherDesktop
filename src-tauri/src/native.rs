//! All coordinates here are physical pixels. WINDOWPLACEMENT is in workspace
//! coordinates for a normal top-level window, unlike GetWindowRect.
use crate::model::*;
use std::{ffi::c_void, mem::size_of, path::Path};
use windows::{
    Win32::{
        Foundation::*,
        Graphics::{Dwm::*, Gdi::*},
        Storage::Packaging::Appx::GetApplicationUserModelId,
        System::Threading::*,
        UI::{HiDpi::*, Shell::*, WindowsAndMessaging::*},
    },
    core::*,
};
// Test processes can only REDUCE their scope. A local marker, a child
// environment setting or the command line independently enables the guard.
// Fail closed when the test folder, process path or sentinels are unavailable.
static PROBE_ONLY: LazyLock<bool> = LazyLock::new(|| {
    std::env::var_os("AETHER_PROBE_ONLY").is_some()
        || std::env::args_os().any(|v| v == "--probe-only")
        || std::env::current_exe()
            .ok()
            .and_then(|v| v.parent().map(|d| d.join("probe-only.flag").is_file()))
            .unwrap_or(true)
});
pub fn isolated() -> bool {
    *PROBE_ONLY
}
fn probe_path(path: &str) -> bool {
    let p = Path::new(path);
    let Some(dir) = std::env::current_exe()
        .ok()
        .and_then(|v| v.parent().map(Path::to_owned))
    else {
        return false;
    };
    p.parent()
        .is_some_and(|a| a.as_os_str().eq_ignore_ascii_case(dir.as_os_str()))
        && p.file_name().and_then(|v| v.to_str()).is_some_and(|v| {
            matches!(
                v.to_ascii_lowercase().as_str(),
                "layoutprobe.exe"
                    | "writerprobe.exe"
                    | "labprobe.exe"
                    | "slowprobe.exe"
                    | "pairprobe.exe"
                    | "editorprobe.exe"
                    | "mediaprobe.exe"
            )
        })
        && Path::new(&format!("{path}.trace")).is_file()
        && Path::new(&format!("{path}.guard")).is_file()
}
pub fn handle(n: isize) -> HWND {
    HWND(n as *mut c_void)
}
pub fn foreground() -> isize {
    unsafe { GetForegroundWindow().0 as isize }
}
pub fn pid(h: HWND) -> u32 {
    let mut p = 0;
    unsafe { GetWindowThreadProcessId(h, Some(&mut p)) };
    p
}
pub fn own(h: HWND) -> bool {
    pid(h) == std::process::id()
}
fn rect(r: RECT) -> Rect {
    Rect {
        x: r.left,
        y: r.top,
        w: r.right - r.left,
        h: r.bottom - r.top,
    }
}
pub fn foreground_rect(h: HWND) -> Option<Rect> {
    unsafe {
        if !IsWindowVisible(h).as_bool() || IsIconic(h).as_bool() || h == GetShellWindow() {
            return None;
        }
    }
    if matches!(
        class(h).as_str(),
        "WorkerW" | "Progman" | "Shell_TrayWnd" | "Shell_SecondaryTrayWnd"
    ) {
        return None;
    }
    real_rect(h)
}
pub fn real_rect(h: HWND) -> Option<Rect> {
    unsafe {
        let mut r = RECT::default();
        if DwmGetWindowAttribute(
            h,
            DWMWA_EXTENDED_FRAME_BOUNDS,
            &mut r as *mut _ as _,
            size_of::<RECT>() as _,
        )
        .is_err()
        {
            GetWindowRect(h, &mut r).ok()?;
        }
        Some(rect(r))
    }
}
use std::{
    collections::HashMap,
    sync::{LazyLock, Mutex},
};
static DEVICES: LazyLock<Mutex<HashMap<String, (String, String)>>> =
    LazyLock::new(Default::default);
pub fn refresh_devices() {
    DEVICES.lock().unwrap_or_else(|e| e.into_inner()).clear();
}
fn device(display: &str) -> (String, String) {
    let mut cache = DEVICES.lock().unwrap_or_else(|e| e.into_inner());
    cache
        .entry(display.to_owned())
        .or_insert_with(|| {
            let mut d = DISPLAY_DEVICEW {
                cb: size_of::<DISPLAY_DEVICEW>() as u32,
                ..Default::default()
            };
            if unsafe {
                EnumDisplayDevicesW(
                    &HSTRING::from(display),
                    0,
                    &mut d,
                    EDD_GET_DEVICE_INTERFACE_NAME,
                )
            }
            .as_bool()
            {
                let utf = |a: &[u16]| {
                    String::from_utf16_lossy(a.split(|v| *v == 0).next().unwrap_or_default())
                };
                (utf(&d.DeviceID), utf(&d.DeviceString))
            } else {
                Default::default()
            }
        })
        .clone()
}
pub fn screen(mon: HMONITOR) -> Option<Screen> {
    unsafe {
        let mut info = MONITORINFOEXW::default();
        info.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as _;
        if !GetMonitorInfoW(mon, &mut info.monitorInfo).as_bool() {
            return None;
        }
        let (mut dpi, mut dy) = (96, 96);
        let _ = GetDpiForMonitor(mon, MDT_EFFECTIVE_DPI, &mut dpi, &mut dy);
        let id = String::from_utf16_lossy(&info.szDevice)
            .trim_end_matches('\0')
            .to_owned();
        let (device, label) = device(&id);
        Some(Screen {
            id,
            device,
            label,
            bounds: rect(info.monitorInfo.rcMonitor),
            work: rect(info.monitorInfo.rcWork),
            dpi,
            primary: info.monitorInfo.dwFlags & 1 != 0,
        })
    }
}
pub fn screens() -> Vec<Screen> {
    unsafe extern "system" fn collect(m: HMONITOR, _: HDC, _: *mut RECT, data: LPARAM) -> BOOL {
        if let Some(s) = screen(m) {
            unsafe { &mut *(data.0 as *mut Vec<Screen>) }.push(s);
        }
        true.into()
    }
    let mut result = Vec::new();
    unsafe {
        let _ = EnumDisplayMonitors(
            None,
            None,
            Some(collect),
            LPARAM(&mut result as *mut _ as _),
        );
    }
    result
}
pub fn point() -> POINT {
    let mut p = POINT::default();
    unsafe {
        let _ = GetCursorPos(&mut p);
    }
    p
}
pub fn at_cursor() -> Option<Screen> {
    unsafe { screen(MonitorFromPoint(point(), MONITOR_DEFAULTTOPRIMARY)) }
}
fn class(h: HWND) -> String {
    let mut b = [0; 256];
    let n = unsafe { GetClassNameW(h, &mut b) };
    String::from_utf16_lossy(&b[..n as usize])
}
pub(crate) fn app_info(process: u32) -> Option<(App, String)> {
    unsafe {
        let hp = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, process).ok()?;
        let mut path = [0u16; 4096];
        let mut size = path.len() as u32;
        let res =
            QueryFullProcessImageNameW(hp, PROCESS_NAME_WIN32, PWSTR(path.as_mut_ptr()), &mut size);
        let (mut start, mut end, mut kernel, mut user) = Default::default();
        let times = GetProcessTimes(hp, &mut start, &mut end, &mut kernel, &mut user);
        let mut id = [0u16; 512];
        let mut n = id.len() as u32;
        let packaged = GetApplicationUserModelId(hp, &mut n, Some(PWSTR(id.as_mut_ptr()))).is_ok();
        let _ = CloseHandle(hp);
        res.ok()?;
        times.ok()?;
        let mut path = String::from_utf16_lossy(&path[..size as usize]);
        let name = Path::new(&path).file_stem()?.to_string_lossy().into_owned();
        if packaged && n > 1 && n <= id.len() as u32 {
            let id = String::from_utf16_lossy(&id[..n as usize - 1]);
            if id.contains('!') {
                path = format!(r"shell:AppsFolder\{id}");
            }
        }
        Some((
            App { name, path },
            format!("{:08x}{:08x}", start.dwHighDateTime, start.dwLowDateTime),
        ))
    }
}
fn process_app(h: HWND, p: u32) -> Option<(App, String)> {
    let (mut app, born) = app_info(p)?;
    if app.name.eq_ignore_ascii_case("ApplicationFrameHost") {
        unsafe extern "system" fn child(h: HWND, data: LPARAM) -> BOOL {
            if class(h) == "Windows.UI.Core.CoreWindow" {
                unsafe { *(data.0 as *mut u32) = pid(h) };
                return false.into();
            }
            true.into()
        }
        let mut process = 0u32;
        unsafe {
            let _ = EnumChildWindows(Some(h), Some(child), LPARAM(&mut process as *mut _ as _));
        }
        if process != 0 {
            app = app_info(process)?.0
        }
    }
    Some((app, born))
}
/// Used only to retain journal entries, never to authorize placement. A valid
/// HWND can be cloaked, untitled or temporarily inaccessible. An inconclusive
/// process query should not delete the user's original geometry.
pub fn possibly_present(original: &Window) -> bool {
    let h = handle(original.hwnd);
    if !unsafe { IsWindow(Some(h)).as_bool() } {
        return false;
    }
    if let Some(current) = window(h) {
        return current.same_live(original);
    }
    let owner = pid(h);
    owner == 0
        || (owner == original.pid && app_info(owner).is_none_or(|(_, born)| born == original.born))
}

pub fn window(h: HWND) -> Option<Window> {
    unsafe {
        if !IsWindowVisible(h).as_bool() || h == GetShellWindow() {
            return None;
        }
        let p = pid(h);
        if p == 0 || p == std::process::id() {
            return None;
        }
        // Skip foreign processes even before fetching their captions in QA.
        let isolated_app = if isolated() {
            let entry = app_info(p)?;
            if !probe_path(&entry.0.path) {
                return None;
            }
            Some(entry)
        } else {
            None
        };
        let ex = GetWindowLongPtrW(h, GWL_EXSTYLE) as u32;
        if ex & (WS_EX_TOOLWINDOW.0 | WS_EX_NOACTIVATE.0) != 0
            || (ex & WS_EX_APPWINDOW.0 == 0 && GetWindow(h, GW_OWNER).is_ok())
        {
            return None;
        }
        let mut cloaked = 0u32;
        let _ = DwmGetWindowAttribute(h, DWMWA_CLOAKED, &mut cloaked as *mut _ as _, 4);
        if cloaked != 0 {
            return None;
        }
        let mut b = [0; 4096];
        let len = GetWindowTextW(h, &mut b);
        if len <= 0 {
            return None;
        }
        if matches!(
            class(h).as_str(),
            "WorkerW"
                | "Progman"
                | "Shell_TrayWnd"
                | "Shell_SecondaryTrayWnd"
                | "WPEOverlappedWallpaper"
                | "Windows.UI.Core.CoreWindow"
                | "MultitaskingViewFrame"
                | "XamlExplorerHostIslandWindow"
        ) {
            return None;
        }
        let (app, born) = match isolated_app {
            Some(v) => v,
            None => process_app(h, p)?,
        };
        if matches!(
            app.name.as_str(),
            "SearchHost"
                | "StartMenuExperienceHost"
                | "ShellExperienceHost"
                | "TextInputHost"
                | "LockApp"
        ) {
            return None;
        }
        let monitor = screen(MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST))?;
        let mut wp = WINDOWPLACEMENT {
            length: size_of::<WINDOWPLACEMENT>() as _,
            ..Default::default()
        };
        GetWindowPlacement(h, &mut wp).ok()?;
        let mut r = rect(wp.rcNormalPosition);
        r.x += monitor.work.x - monitor.bounds.x;
        r.y += monitor.work.y - monitor.bounds.y;
        if r.w <= 0 || r.h <= 0 {
            return None;
        }
        let minimized = IsIconic(h).as_bool();
        Some(Window {
            hwnd: h.0 as isize,
            pid: p,
            born,
            app,
            title: String::from_utf16_lossy(&b[..len as usize]),
            rect: r,
            screen: monitor,
            minimized,
            maximized: IsZoomed(h).as_bool()
                || minimized && wp.flags.0 & WPF_RESTORETOMAXIMIZED.0 != 0,
        })
    }
}
pub fn windows() -> Vec<Window> {
    unsafe extern "system" fn collect(h: HWND, data: LPARAM) -> BOOL {
        if let Some(w) = window(h) {
            unsafe { &mut *(data.0 as *mut Vec<Window>) }.push(w);
        }
        true.into()
    }
    let mut result = Vec::new();
    unsafe {
        let _ = EnumWindows(Some(collect), LPARAM(&mut result as *mut _ as _));
    }
    result
}
pub fn check(w: &Window) -> std::result::Result<HWND, String> {
    if isolated() && !probe_path(&w.app.path) {
        return Err("隔离测试拒绝操作外部窗口".into());
    }
    let h = handle(w.hwnd);
    if !window(h).is_some_and(|v| v.same_live(w)) {
        return Err("窗口已关闭或发生变化，请刷新后重试".into());
    }
    if unsafe { IsHungAppWindow(h).as_bool() || !window_enabled(h) } {
        return Err("应用暂时无响应或正在显示对话框".into());
    }
    Ok(h)
}
/// A background utility or a system surface must not enter automatic layout.
pub fn automatic_candidate(w: &Window) -> bool {
    let h = handle(w.hwnd);
    if w.rect.w < 160
        || w.rect.h < 96
        || !crate::model::valid_path(&w.app.path)
        || matches!(
            w.app.name.to_ascii_lowercase().as_str(),
            "explorer"
                | "dwm"
                | "shellexperiencehost"
                | "applicationframehost"
                | "lockapp"
                | "systemsettingsbroker"
                | "taskmgr"
                | "sihost"
                | "securityhealthsystray"
                | "credentialsuihost"
                | "consent"
        )
        || matches!(
            class(h).as_str(),
            "#32770" | "CabinetWClass" | "OperationStatusWindow" | "Shell_TrayWnd" | "WorkerW"
        )
    {
        return false;
    }
    unsafe {
        let ex = GetWindowLongPtrW(h, GWL_EXSTYLE) as u32;
        if ex & (WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TOPMOST).0 != 0
            || GetWindow(h, GW_OWNER).is_ok()
            || !window_enabled(h)
            || IsHungAppWindow(h).as_bool()
        {
            return false;
        }
        let style = GetWindowLongPtrW(h, GWL_STYLE) as u32;
        if style & (WS_CAPTION | WS_THICKFRAME).0 == 0 {
            return false;
        }
    }
    if !w.minimized
        && !w.maximized
        && let Some(r) = real_rect(h)
    {
        let b = &w.screen.bounds;
        if r.x <= b.x && r.y <= b.y && r.w >= b.w && r.h >= b.h {
            return false;
        }
    }
    true
}
fn window_enabled(h: HWND) -> bool {
    unsafe { windows::Win32::UI::Input::KeyboardAndMouse::IsWindowEnabled(h).as_bool() }
}
pub fn activate(w: &Window, minimize: bool) -> std::result::Result<(), String> {
    let h = check(w)?;
    unsafe {
        if minimize && !IsIconic(h).as_bool() {
            if !ShowWindowAsync(h, SW_MINIMIZE).as_bool() {
                return Err("最小化请求被拒绝".into());
            }
        } else {
            if IsIconic(h).as_bool() {
                let _ = ShowWindowAsync(h, SW_RESTORE);
            }
            if !SetForegroundWindow(h).as_bool() && GetForegroundWindow() != h {
                return Err("Windows 拒绝切换到此窗口，请检查权限".into());
            }
        }
    }
    Ok(())
}
/// Some applications apply a cached normal rect after handling SW_RESTORE.
/// Correct only a verified transition to the normal state, at most once.
pub fn correct_normal(current: &Window, r: &Rect) -> bool {
    let Ok(h) = check(current) else { return false };
    unsafe {
        if IsIconic(h).as_bool() || IsZoomed(h).as_bool() {
            return false;
        }
        SetWindowPos(
            h,
            None,
            r.x,
            r.y,
            r.w,
            r.h,
            SWP_NOZORDER | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS,
        )
        .is_ok()
    }
}
pub fn place(
    current: &Window,
    target: &Window,
    s: &Screen,
    r: &Rect,
) -> std::result::Result<(), String> {
    let h = check(current)?;
    unsafe {
        let mut wp = WINDOWPLACEMENT {
            length: size_of::<WINDOWPLACEMENT>() as _,
            ..Default::default()
        };
        GetWindowPlacement(h, &mut wp).map_err(|e| e.to_string())?;
        let left = r.x - s.work.x + s.bounds.x;
        let top = r.y - s.work.y + s.bounds.y;
        wp.rcNormalPosition = RECT {
            left,
            top,
            right: left + r.w,
            bottom: top + r.h,
        };
        wp.flags = WPF_ASYNCWINDOWPLACEMENT;
        if target.minimized && target.maximized {
            wp.flags |= WPF_RESTORETOMAXIMIZED;
        }
        wp.showCmd = if target.minimized {
            SW_SHOWMINNOACTIVE
        } else if target.maximized {
            SW_SHOWMAXIMIZED
        } else {
            SW_SHOWNOACTIVATE
        }
        .0 as u32;
        SetWindowPlacement(h, &wp).map_err(|e| format!("位置设置失败 · {e}"))
    }
}
pub fn open_folder(path: &Path) -> std::result::Result<(), String> {
    if isolated() || !crate::wall_library::local(path).is_some_and(|m| m.is_dir()) {
        return Err("目录不可用".into());
    }
    let name = HSTRING::from(path.as_os_str());
    let handle = unsafe { ShellExecuteW(None, w!("open"), &name, None, None, SW_SHOWNORMAL) };
    if handle.0 as isize <= 32 {
        return Err("无法打开目录".into());
    }
    Ok(())
}
pub fn launch(path: &str) -> std::result::Result<(), String> {
    if isolated() && !probe_path(path) {
        return Err("隔离测试只允许打开同目录测试程序".into());
    }
    if !path.starts_with("shell:AppsFolder\\")
        && !path.starts_with("ms-settings:")
        && !Path::new(path).is_file()
    {
        return Err("找不到应用，请检查启动路径".into());
    }
    let target = HSTRING::from(path);
    let result = unsafe { ShellExecuteW(None, w!("open"), &target, None, None, SW_SHOWNORMAL) };
    if result.0 as isize <= 32 {
        Err(format!("启动失败 · Windows 错误 {}", result.0 as isize))
    } else {
        Ok(())
    }
}
pub fn backdrop(h: HWND, dark: bool) -> u32 {
    unsafe {
        let dark = BOOL::from(dark);
        let _ = DwmSetWindowAttribute(h, DWMWA_USE_IMMERSIVE_DARK_MODE, &dark as *const _ as _, 4);
        let corner = DWMWCP_ROUND;
        let _ = DwmSetWindowAttribute(
            h,
            DWMWA_WINDOW_CORNER_PREFERENCE,
            &corner as *const _ as _,
            4,
        );
        let _ = DwmExtendFrameIntoClientArea(
            h,
            &windows::Win32::UI::Controls::MARGINS {
                cxLeftWidth: -1,
                cxRightWidth: -1,
                cyTopHeight: -1,
                cyBottomHeight: -1,
            },
        );
        let kind = DWMSBT_TRANSIENTWINDOW;
        u32::from(
            DwmSetWindowAttribute(h, DWMWA_SYSTEMBACKDROP_TYPE, &kind as *const _ as _, 4).is_ok(),
        )
    }
}
