//! Filename notifications only. The I/O buffer and OVERLAPPED live until the
//! completion has been drained, including the cancellation path.
use crate::files::Catalog;
use std::{
    path::{Component, Path, PathBuf},
    sync::{Weak, atomic::Ordering::*},
};
use windows::{
    Win32::{
        Foundation::{CloseHandle, HANDLE, WAIT_OBJECT_0, WAIT_TIMEOUT},
        Storage::FileSystem::*,
        System::{
            IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED},
            Threading::{CreateEventW, ResetEvent, WaitForSingleObject},
        },
    },
    core::HSTRING,
};
struct Handle(HANDLE);
impl Drop for Handle {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}
fn decode(root: &Path, bytes: &[u8]) -> Option<Vec<PathBuf>> {
    let mut out = Vec::new();
    let mut rem = bytes;
    loop {
        let next = u32::from_le_bytes(rem.get(0..4)?.try_into().ok()?) as usize;
        let size = u32::from_le_bytes(rem.get(8..12)?.try_into().ok()?) as usize;
        if size == 0 || size % 2 != 0 {
            return None;
        }
        let wide = rem
            .get(12..12 + size)?
            .as_chunks::<2>()
            .0
            .iter()
            .map(|p| u16::from_le_bytes([p[0], p[1]]))
            .collect::<Vec<_>>();
        if let Ok(s) = String::from_utf16(&wide) {
            let path = Path::new(&s);
            if path.components().all(|c| matches!(c, Component::Normal(_)))
                && let Some(parent) = path.parent()
            {
                out.push(if parent.as_os_str().is_empty() {
                    root.to_owned()
                } else {
                    root.join(parent)
                });
            }
        }
        if next == 0 {
            break;
        }
        if next < 12 + size {
            return None;
        }
        rem = rem.get(next..)?;
    }
    Some(out)
}
fn run(root: &Path, catalog: &Weak<Catalog>) -> Option<()> {
    unsafe {
        let folder = Handle(
            CreateFileW(
                &HSTRING::from(root.as_os_str()),
                FILE_LIST_DIRECTORY.0,
                FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
                None,
                OPEN_EXISTING,
                FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OVERLAPPED | FILE_FLAG_OPEN_REPARSE_POINT,
                None,
            )
            .ok()?,
        );
        let event = Handle(CreateEventW(None, true, false, None).ok()?);
        let mut words = vec![0u32; 16384];
        loop {
            let mut ov = OVERLAPPED {
                hEvent: event.0,
                ..Default::default()
            };
            ResetEvent(event.0).ok()?;
            ReadDirectoryChangesW(
                folder.0,
                words.as_mut_ptr().cast(),
                (words.len() * 4) as u32,
                true,
                FILE_NOTIFY_CHANGE_DIR_NAME | FILE_NOTIFY_CHANGE_FILE_NAME,
                None,
                Some(&mut ov),
                None,
            )
            .ok()?;
            let mut used = 0;
            loop {
                let wait = WaitForSingleObject(event.0, 750);
                if wait == WAIT_OBJECT_0 {
                    break;
                }
                if wait != WAIT_TIMEOUT || catalog.upgrade().is_none_or(|c| c.stop.load(Acquire)) {
                    let _ = CancelIoEx(folder.0, Some(&ov));
                    let _ = GetOverlappedResult(folder.0, &ov, &mut used, true);
                    return Some(());
                }
            }
            GetOverlappedResult(folder.0, &ov, &mut used, true).ok()?;
            let c = catalog.upgrade()?;
            if c.stop.load(Acquire) {
                return Some(());
            }
            let bytes = std::slice::from_raw_parts(words.as_ptr().cast::<u8>(), used as usize);
            match decode(root, bytes) {
                Some(paths) => c.changed(paths),
                None => c.overflow.store(true, Release),
            }
        }
    }
}
pub fn start(root: PathBuf, catalog: Weak<Catalog>) {
    std::thread::spawn(move || {
        if run(&root, &catalog).is_none()
            && let Some(c) = catalog.upgrade()
        {
            c.overflow.store(true, Release)
        }
    });
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reject_escape_and_overflow() {
        let r = Path::new("C:\\");
        assert!(decode(r, &[]).is_none());
        for (s, n) in [("..\\escape", 0), ("C:\\X", 0), ("新建\\题目.md", 1)] {
            let mut buf = vec![0; 8];
            let bytes = s
                .encode_utf16()
                .flat_map(u16::to_le_bytes)
                .collect::<Vec<_>>();
            buf.extend_from_slice(&(bytes.len() as u32).to_le_bytes());
            buf.extend(bytes);
            assert_eq!(decode(r, &buf).unwrap().len(), n);
        }
    }
}
