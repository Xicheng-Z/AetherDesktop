//! The only allowed control target is a unique, non-activating Wallpaper
//! Engine pop-out created by this process. No monitor control, global pause,
//! user-window close, reparenting, or launch of an inactive engine.
use crate::{Res, metric, model::Rect, native, wall_library};
use std::{
    collections::HashSet,
    os::windows::process::CommandExt,
    path::{Path, PathBuf},
    process::Command,
    sync::{
        Mutex,
        atomic::{AtomicBool, AtomicIsize, AtomicU32, AtomicU64, Ordering::*},
    },
    thread,
    time::Duration,
};
use tauri::AppHandle;
use windows::{
    Win32::{Foundation::*, UI::WindowsAndMessaging::*},
    core::{BOOL, HSTRING, w},
};

static LOST: AtomicBool = AtomicBool::new(false);
/// WinEvent only invalidates the exact HWND we registered. Normal close
/// clears the token first, so it cannot mark the next project as lost.
pub fn destroyed(h: HWND) {
    if !h.0.is_null()
        && HANDLE
            .compare_exchange(h.0 as isize, 0, AcqRel, Acquire)
            .is_ok()
    {
        LOST.store(true, Release);
        crate::desktop::refresh_media();
    }
}
pub fn lost() -> bool {
    LOST.swap(false, AcqRel)
}
static EXIT: AtomicBool = AtomicBool::new(false);
static SEQ: AtomicU64 = AtomicU64::new(0);
static ACTIVE: Mutex<Option<Session>> = Mutex::new(None);
static HANDLE: AtomicIsize = AtomicIsize::new(0);
static PID: AtomicU32 = AtomicU32::new(0);

struct Process {
    pid: u32,
    born: String,
    exe: PathBuf,
}
impl Process {
    fn same(&self) -> bool {
        native::app_info(self.pid)
            .is_some_and(|(a, b)| b == self.born && self.exe == Path::new(&a.path))
    }
    fn client(&self) -> Res<Command> {
        if !self.same() || wall_library::local(&self.exe).is_none() {
            return Err("原 Wallpaper Engine 进程已退出".into());
        }
        let mut cmd = Command::new(&self.exe);
        cmd.current_dir(self.exe.parent().ok_or("引擎目录不可用")?)
            .creation_flags(0x08000000)
            .arg("-control");
        Ok(cmd)
    }
}
fn running() -> Option<Process> {
    unsafe extern "system" fn collect(h: HWND, data: LPARAM) -> BOOL {
        unsafe { &mut *(data.0 as *mut HashSet<u32>) }.insert(native::pid(h));
        true.into()
    }
    let dirs = wall_library::engine_dirs();
    let mut ids = HashSet::<u32>::new();
    unsafe {
        let _ = EnumWindows(Some(collect), LPARAM(&mut ids as *mut _ as _));
    }
    ids.into_iter().find_map(|pid| {
        let (app, born) = native::app_info(pid)?;
        let exe = PathBuf::from(app.path);
        let name = exe.file_name()?.to_str()?;
        if !matches!(
            name.to_ascii_lowercase().as_str(),
            "wallpaper64.exe" | "wallpaper32.exe"
        ) {
            return None;
        }
        let dir = exe.parent()?.as_os_str();
        if !dirs.iter().any(|d| d.as_os_str().eq_ignore_ascii_case(dir)) {
            return None;
        }
        wall_library::local(&exe).filter(|m| m.is_file())?;
        Some(Process { pid, born, exe })
    })
}
pub fn available() -> bool {
    running().is_some()
}
struct Session {
    host: Process,
    name: String,
    hwnd: isize,
    project: PathBuf,
    bounds: Rect,
}
fn locate(name: &str) -> Option<HWND> {
    unsafe { FindWindowW(w!("WPEOverlappedWallpaper"), &HSTRING::from(name)).ok() }
}
impl Session {
    fn valid(&self) -> bool {
        self.host.same()
            && locate(&self.name)
                .is_some_and(|h| h.0 as isize == self.hwnd && native::pid(h) == self.host.pid)
    }
    fn remove(&self) -> bool {
        if !self.host.same() {
            return true;
        }
        if self.hwnd != 0 && !self.valid() {
            return locate(&self.name).is_none();
        }
        let Ok(mut cli) = self.host.client() else {
            return false;
        };
        // Never omit -location. Requests only address this session's generated ID.
        if cli
            .args(["closeWallpaper", "-location", &self.name])
            .spawn()
            .is_err()
        {
            return false;
        }
        for _ in 0..36 {
            thread::sleep(Duration::from_millis(32));
            if locate(&self.name).is_none() {
                return true;
            }
        }
        false
    }
}
fn detach(app: &AppHandle, slot: &mut Option<Session>) {
    HANDLE.store(0, Release);
    if let Some(previous) = slot.take() {
        let ok = previous.remove();
        metric(app, "engine_closed", u8::from(ok) as f64);
        if !ok {
            *slot = Some(previous)
        }
    }
}
pub fn close(app: &AppHandle) {
    detach(app, &mut ACTIVE.lock().unwrap_or_else(|e| e.into_inner()));
}
pub fn exit(app: &AppHandle) {
    EXIT.store(true, Release);
    close(app)
}
pub fn source() -> Option<HWND> {
    let h = HANDLE.load(Acquire);
    if h == 0 {
        return None;
    }
    let h = native::handle(h);
    (native::pid(h) == PID.load(Acquire) && unsafe { IsWindowVisible(h).as_bool() }).then_some(h)
}
/// Only update a verified Aether pop-out. Never omit the target or use a
/// monitor identifier. The documented RAW delimiters must reach the client
/// verbatim, including the JSON quotes. No command shell is involved.
pub fn apply_project(project: &Path, json: &str) -> Res<bool> {
    if json.encode_utf16().count() > 20000 || json.contains(")~END") || json.contains("RAW~(") {
        return Err("参数超出引擎命令范围".into());
    }
    let slot = ACTIVE.lock().unwrap_or_else(|e| e.into_inner());
    let Some(s) = slot
        .as_ref()
        .filter(|s| s.project == project && s.valid() && source().is_some())
    else {
        return Ok(false);
    };
    let mut cmd = s.host.client()?;
    let mut child = cmd
        .args(["applyProperties", "-location", &s.name, "-properties"])
        .raw_arg(format!("RAW~({json})~END"))
        .spawn()
        .map_err(|_| "无法提交引擎参数")?;
    for _ in 0..100 {
        match child.try_wait() {
            Ok(Some(status)) if status.success() => return Ok(true),
            Ok(None) => thread::sleep(Duration::from_millis(12)),
            _ => return Err("引擎控制请求失败".into()),
        }
    }
    Err("引擎响应超时，请稍后重试".into())
}
fn name() -> String {
    format!(
        "AetherLive-{}-{}-{}",
        std::process::id(),
        crate::store::now(),
        SEQ.fetch_add(1, Relaxed)
    )
}
pub fn open(app: &AppHandle, project: &Path, r: &Rect) -> Res<()> {
    if EXIT.load(Acquire) || !wall_library::live_project(project) {
        return Err("引擎项目已失效，请刷新壁纸库".into());
    }
    let mut slot = ACTIVE.lock().unwrap_or_else(|e| e.into_inner());
    if EXIT.load(Acquire) {
        return Err("已退出".into());
    }
    if slot
        .as_ref()
        .is_some_and(|s| s.project == project && s.bounds == *r && s.valid() && source().is_some())
    {
        return Ok(());
    }
    let host = running().ok_or("请先启动 Wallpaper Engine")?;
    detach(app, &mut slot);
    if slot.is_some() {
        return Err("上一渲染窗尚未退出，请稍后重试".into());
    }
    let key = name();
    if locate(&key).is_some() {
        return Err("渲染窗名称已占用".into());
    }
    // The engine's client area is a physical-pixel texture. Let DWM crop
    // the frame, without upscaling a lower-resolution intermediate.
    let (width, height) = (r.w.max(1), r.h.max(1));
    let mut cli = host.client()?;
    cli.args(["openWallpaper", "-file"])
        .arg(project)
        .args([
            "-playInWindow",
            &key,
            "-width",
            &width.to_string(),
            "-height",
            &height.to_string(),
            "-x",
            &r.x.to_string(),
            "-y",
            &r.y.to_string(),
            "-activate",
            "0",
            "-borderless",
            "1",
        ])
        .spawn()
        .map_err(|_| "无法请求独立渲染窗")?;
    let mut new = Session {
        host,
        name: key,
        hwnd: 0,
        project: project.to_owned(),
        bounds: r.clone(),
    };
    for _ in 0..120 {
        thread::sleep(Duration::from_millis(40));
        if let Some(h) = locate(&new.name)
            && native::pid(h) == new.host.pid
            && unsafe { IsWindowVisible(h).as_bool() }
        {
            new.hwnd = h.0 as isize;
            if !new.valid() || EXIT.load(Acquire) {
                break;
            }
            // Only the just-created, named pop-out may be placed behind the canvas.
            // This never changes the position or style of a user's application.
            let x = unsafe { GetSystemMetrics(SM_XVIRTUALSCREEN) } - width - 192;
            if unsafe {
                SetWindowPos(
                    h,
                    Some(HWND_BOTTOM),
                    x,
                    r.y,
                    0,
                    0,
                    SWP_ASYNCWINDOWPOS | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER,
                )
            }
            .is_err()
            {
                break;
            }
            thread::sleep(Duration::from_millis(155));
            if !new.valid() {
                break;
            }
            let mut client = RECT::default();
            let mut outer = RECT::default();
            if unsafe {
                GetClientRect(h, &mut client).is_ok() && GetWindowRect(h, &mut outer).is_ok()
            } && (client.right != width || client.bottom != height)
                && new.valid()
            {
                // Some versions initially constrain the pop-out to rcWork.
                let dx = outer.right - outer.left - client.right;
                let dy = outer.bottom - outer.top - client.bottom;
                let _ = unsafe {
                    SetWindowPos(
                        h,
                        Some(HWND_BOTTOM),
                        x,
                        r.y,
                        width + dx,
                        height + dy,
                        SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS | SWP_NOOWNERZORDER,
                    )
                };
                thread::sleep(Duration::from_millis(130));
            }
            if !new.valid() {
                break;
            }
            if unsafe { GetClientRect(h, &mut client).is_ok() } {
                metric(app, "engine_width", client.right as f64);
                metric(app, "engine_height", client.bottom as f64);
            }
            LOST.store(false, Release);
            PID.store(new.host.pid, Release);
            HANDLE.store(new.hwnd, Release);
            *slot = Some(new);
            metric(app, "engine_open", 1.);
            return Ok(());
        }
        if EXIT.load(Acquire) {
            break;
        }
    }
    *slot = Some(new);
    detach(app, &mut slot);
    Err("引擎没有提供可用的独立渲染窗，已回退到内置背景".into())
}

#[cfg(test)]
mod tests {
    #[test]
    fn separate_unique_targets() {
        let a = super::name();
        assert_ne!(a, super::name());
        assert!(
            a.starts_with("AetherLive-")
                && a.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
        );
    }
}
