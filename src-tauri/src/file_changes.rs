//! Read-only NTFS change checkpoints. Open the ordinary drive root with
//! attribute access only, never a raw disk or an elevated volume handle.
//! Unprivileged version-2 records may omit names. Only parent IDs are needed.
use serde::{Deserialize, Serialize};
use std::{collections::HashSet, path::Path};
use windows::{
    Win32::{
        Foundation::{CloseHandle, HANDLE},
        Storage::FileSystem::*,
        System::IO::DeviceIoControl,
    },
    core::HSTRING,
};

struct Directory(HANDLE);
impl Drop for Directory {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}
fn directory(p: &Path) -> Option<Directory> {
    unsafe {
        let h = CreateFileW(
            &HSTRING::from(p.as_os_str()),
            FILE_READ_ATTRIBUTES.0,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            None,
            OPEN_EXISTING,
            FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT,
            None,
        )
        .ok()?;
        Some(Directory(h))
    }
}
#[derive(Default, Debug, Copy, Clone, PartialEq)]
pub struct Stamp {
    pub id: u64,
    pub time: u64,
}
pub fn stamp(path: &Path) -> Option<Stamp> {
    let d = directory(path)?;
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    unsafe {
        GetFileInformationByHandle(d.0, &mut info).ok()?;
    }
    if info.dwFileAttributes & 0x410 != 0x10 {
        return None;
    }
    let t = info.ftLastWriteTime;
    Some(Stamp {
        id: ((info.nFileIndexHigh as u64) << 32) | info.nFileIndexLow as u64,
        time: ((t.dwHighDateTime as u64) << 32) | t.dwLowDateTime as u64,
    })
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Volume {
    pub drive: String,
    pub serial: u32,
    pub journal: u64,
    pub first: i64,
    pub next: i64,
}
fn read64(buf: &[u8], i: usize) -> Option<u64> {
    Some(u64::from_le_bytes(buf.get(i..i + 8)?.try_into().ok()?))
}
fn query(h: HANDLE) -> Option<(u64, i64, i64)> {
    let mut out = [0u64; 10];
    let mut size = 0;
    unsafe {
        DeviceIoControl(
            h,
            0x900f4,
            None,
            0,
            Some(out.as_mut_ptr().cast()),
            80,
            Some(&mut size),
            None,
        )
        .ok()?;
    }
    (size >= 32).then_some((out[0], out[1].max(out[3]) as i64, out[2] as i64))
}
pub fn checkpoints(roots: &[std::path::PathBuf]) -> Option<Vec<Volume>> {
    let mut drives = Vec::<Volume>::new();
    for dir in roots {
        let s = dir.to_str()?;
        let drive = s.get(..3)?.to_ascii_uppercase();
        if !drive.as_bytes()[0].is_ascii_alphabetic() || !drive.ends_with(":\\") {
            continue;
        }
        if drives.iter().any(|v| v.drive == drive) {
            continue;
        }
        let mut serial = 0;
        unsafe {
            GetVolumeInformationW(
                &HSTRING::from(&drive),
                None,
                Some(&mut serial),
                None,
                None,
                None,
            )
            .ok()?;
        }
        let (journal, first, next) = directory(Path::new(&drive))
            .and_then(|d| query(d.0))
            .unwrap_or_default();
        drives.push(Volume {
            drive,
            serial,
            journal,
            first,
            next,
        });
    }
    Some(drives)
}
#[repr(C)]
struct ReadRequest {
    start: i64,
    reason: u32,
    only_closed: u32,
    timeout: u64,
    wait: u64,
    journal: u64,
    min: u16,
    max: u16,
    reserved: u32,
}
fn parse(bytes: &[u8], ids: &mut HashSet<u64>) -> Option<i64> {
    let next = read64(bytes, 0)? as i64;
    let mut off = 8;
    while off < bytes.len() {
        let n = u32::from_le_bytes(bytes.get(off..off + 4)?.try_into().ok()?) as usize;
        if n < 60 || off + n > bytes.len() || bytes.get(off + 4..off + 6)? != [2, 0] {
            return None;
        }
        let parent = read64(bytes, off + 16)?;
        if parent == 0 {
            return None;
        }
        ids.insert(parent);
        if bytes[off + 52] & 0x10 != 0 {
            ids.insert(read64(bytes, off + 8)?);
        }
        if ids.len() > 250000 {
            return None;
        }
        off += n;
    }
    Some(next)
}
pub fn changes(old: &Volume, now: &Volume) -> Option<HashSet<u64>> {
    if now.journal == 0
        || old.journal != now.journal
        || old.next < now.first
        || old.next > now.next
        || old.serial != now.serial
    {
        return None;
    }
    let mut ids = HashSet::new();
    if old.next == now.next {
        return Some(ids);
    }
    let h = directory(Path::new(&now.drive))?;
    let mut request = ReadRequest {
        start: old.next,
        reason: 0x13300,
        only_closed: 0,
        timeout: 0,
        wait: 0,
        journal: old.journal,
        min: 2,
        max: 2,
        reserved: 0,
    };
    let mut buf = vec![0u64; 8192];
    while request.start < now.next {
        let mut size = 0;
        unsafe {
            DeviceIoControl(
                h.0,
                0x903ab,
                Some((&request as *const ReadRequest).cast()),
                std::mem::size_of::<ReadRequest>() as u32,
                Some(buf.as_mut_ptr().cast()),
                65536,
                Some(&mut size),
                None,
            )
            .ok()?;
            if size > 65536 {
                return None;
            }
            let next = parse(
                std::slice::from_raw_parts(buf.as_ptr().cast(), size as usize),
                &mut ids,
            )?;
            if next <= request.start {
                return None;
            }
            request.start = next;
        }
    }
    Some(ids)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn names_not_required_and_invalid_replay_falls_back() {
        let mut bytes = [0u8; 72];
        bytes[8] = 64;
        bytes[12] = 2;
        bytes[24] = 32;
        let mut set = HashSet::new();
        assert!(parse(&bytes, &mut set).is_some());
        assert!(set.contains(&32));
        assert_eq!(parse(&bytes[..12], &mut set), None);
        bytes[12] = 3;
        assert_eq!(parse(&bytes, &mut set), None);
        let old = Volume {
            drive: "C:\\".into(),
            serial: 3,
            journal: 9,
            first: 1,
            next: 11,
        };
        let mut new = old.clone();
        new.first = 12;
        new.next = 15;
        assert!(changes(&old, &new).is_none());
        new.first = 1;
        new.journal = 10;
        assert!(changes(&old, &new).is_none());
    }
}
