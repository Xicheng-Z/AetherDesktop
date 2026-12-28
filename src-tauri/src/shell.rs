//! Shell work runs off the GUI thread, on a COM-initialized worker.
use crate::model::App;
use base64::{Engine, engine::general_purpose::STANDARD};
use std::{
    collections::HashSet,
    mem::size_of,
    path::{Path, PathBuf},
};
use windows::{
    Win32::{
        Foundation::{HWND, SIZE},
        Graphics::Gdi::*,
        System::Com::*,
        UI::Shell::*,
    },
    core::{HSTRING, Interface, PWSTR, w},
};
use winreg::{RegKey, enums::*};

pub fn in_sta<T>(work: impl FnOnce() -> T) -> T {
    struct Apartment(bool);
    impl Drop for Apartment {
        fn drop(&mut self) {
            if self.0 {
                unsafe { CoUninitialize() }
            }
        }
    }
    let _apt = Apartment(unsafe {
        CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE).is_ok()
    });
    work()
}
fn take(p: PWSTR) -> String {
    if p.is_null() {
        return String::new();
    }
    unsafe {
        let value = p.to_string().unwrap_or_default();
        CoTaskMemFree(Some(p.0 as _));
        value
    }
}
fn walk(path: &Path, out: &mut Vec<App>, depth: u8) {
    if depth > 10 {
        return;
    }
    let Ok(dir) = path.read_dir() else { return };
    for e in dir.flatten() {
        let Ok(ft) = e.file_type() else { continue };
        let file = e.path();
        if ft.is_dir() {
            walk(&file, out, depth + 1)
        } else if ft.is_file()
            && file
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("lnk") || e.eq_ignore_ascii_case("exe"))
        {
            let name = file
                .file_stem()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned();
            out.push(App {
                name,
                path: file.to_string_lossy().into_owned(),
            });
        }
    }
}
fn packages(out: &mut Vec<App>) -> windows::core::Result<()> {
    unsafe {
        let folder: IShellItem = SHGetKnownFolderItem(&FOLDERID_AppsFolder, KF_FLAG_DEFAULT, None)?;
        let items: IEnumShellItems = folder.BindToHandler(None, &BHID_EnumItems)?;
        loop {
            let mut elems = [None];
            if items.Next(&mut elems, None).is_err() {
                break;
            }
            let Some(item) = elems[0].take() else { break };
            let Ok(id) = item.GetDisplayName(SIGDN_PARENTRELATIVEPARSING) else {
                continue;
            };
            let id = take(id);
            if !id.contains('!') || id.contains(['\\', '/']) {
                continue;
            }
            if let Ok(name) = item.GetDisplayName(SIGDN_NORMALDISPLAY) {
                out.push(App {
                    name: take(name),
                    path: format!(r"shell:AppsFolder\{id}"),
                });
            }
        }
    }
    Ok(())
}
pub fn personal_folders() -> Vec<PathBuf> {
    in_sta(|| {
        [
            FOLDERID_Desktop,
            FOLDERID_Documents,
            FOLDERID_Downloads,
            FOLDERID_Pictures,
            FOLDERID_Music,
            FOLDERID_Videos,
        ]
        .iter()
        .filter_map(|g| unsafe {
            SHGetKnownFolderPath(g, KF_FLAG_DONT_VERIFY, None)
                .ok()
                .map(|v| PathBuf::from(take(v)))
        })
        .collect()
    })
}
pub fn installed() -> Vec<App> {
    in_sta(|| {
        let mut apps = Vec::new();
        for guid in [FOLDERID_StartMenu, FOLDERID_CommonStartMenu] {
            if let Ok(folder) = unsafe { SHGetKnownFolderPath(&guid, KF_FLAG_DEFAULT, None) } {
                walk(Path::new(&take(folder)), &mut apps, 0);
            }
        }
        let _ = packages(&mut apps);
        let mut names: HashSet<_> = apps.iter().map(|v| v.name.to_lowercase()).collect();
        for hive in [HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE] {
            if let Ok(key) = RegKey::predef(hive)
                .open_subkey(r"Software\Microsoft\Windows\CurrentVersion\App Paths")
            {
                for name in key.enum_keys().flatten() {
                    let Ok(k) = key.open_subkey(&name) else {
                        continue;
                    };
                    if let Ok(path) = k.get_value::<String, _>("") {
                        let path = path.trim_matches('"');
                        let name = name.trim_end_matches(".exe").to_owned();
                        if path.to_lowercase().ends_with(".exe")
                            && !path.starts_with(r"\\")
                            && Path::new(path).is_file()
                            && names.insert(name.to_lowercase())
                        {
                            apps.push(App {
                                name,
                                path: path.into(),
                            });
                        }
                    }
                }
            }
        }
        let mut seen = HashSet::new();
        apps.retain(|v| !v.name.is_empty() && seen.insert(v.path.to_lowercase()));
        apps.sort_by_cached_key(|v| v.name.to_lowercase());
        apps
    })
}
pub fn icon(path: &str) -> Option<String> {
    in_sta(|| unsafe {
        let item: IShellItem = SHCreateItemFromParsingName(&HSTRING::from(path), None).ok()?;
        let factory: IShellItemImageFactory = item.cast().ok()?;
        // Fit a magnified 42-DIP icon at 200% DPI. Avoid retaining the
        // full 256/512 pixel source for every small launcher entry.
        let bitmap = factory
            .GetImage(SIZE { cx: 112, cy: 112 }, SIIGBF_ICONONLY)
            .ok()?;
        let result = encode(bitmap);
        let _ = DeleteObject(bitmap.into());
        result
    })
}
fn encode(bitmap: HBITMAP) -> Option<String> {
    let mut bmp = BITMAP::default();
    unsafe {
        if GetObjectW(
            bitmap.into(),
            size_of::<BITMAP>() as _,
            Some(&mut bmp as *mut _ as _),
        ) == 0
        {
            return None;
        }
        let (width, height) = (bmp.bmWidth, bmp.bmHeight.abs());
        if !(1..=1024).contains(&width) || !(1..=1024).contains(&height) {
            return None;
        }
        let mut info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as _,
                biWidth: width,
                biHeight: -height,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut data = vec![0u8; (width * height * 4) as usize];
        let dc = GetDC(None);
        let rows = GetDIBits(
            dc,
            bitmap,
            0,
            height as _,
            Some(data.as_mut_ptr() as _),
            &mut info,
            DIB_RGB_COLORS,
        );
        ReleaseDC(None, dc);
        if rows != height {
            return None;
        }
        for p in data.as_chunks_mut::<4>().0 {
            p.swap(0, 2);
            let alpha = p[3] as u32;
            if alpha > 0 && alpha < 255 {
                for v in &mut p[..3] {
                    *v = ((*v as u32 * 255 + alpha / 2) / alpha).min(255) as u8
                }
            }
        }
        let mut bytes = Vec::new();
        {
            let mut encoder = png::Encoder::new(&mut bytes, width as _, height as _);
            encoder.set_color(png::ColorType::Rgba);
            encoder.set_depth(png::BitDepth::Eight);
            let mut writer = encoder.write_header().ok()?;
            writer.write_image_data(&data).ok()?;
        }
        Some(format!("data:image/png;base64,{}", STANDARD.encode(bytes)))
    }
}
const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const VALUE: &str = "Aether Desktop";
fn autostart_cmd() -> std::io::Result<String> {
    Ok(format!(
        "\"{}\" --background",
        std::env::current_exe()?.display()
    ))
}
pub fn autostart() -> bool {
    let value = RegKey::predef(HKEY_CURRENT_USER)
        .open_subkey(RUN)
        .and_then(|k| k.get_value::<String, _>(VALUE));
    matches!((value,autostart_cmd()),(Ok(a),Ok(b)) if a==b)
}
pub fn startup(enabled: bool) -> std::io::Result<()> {
    let key = RegKey::predef(HKEY_CURRENT_USER)
        .open_subkey_with_flags(RUN, KEY_QUERY_VALUE | KEY_SET_VALUE)?;
    if enabled {
        key.set_value(VALUE, &autostart_cmd()?)?
    } else if autostart() {
        key.delete_value(VALUE)?
    }
    Ok(())
}
pub enum Selection {
    Import,
    Export,
    Executable,
    Media,
    Folder,
}
pub fn dialog(owner: HWND, kind: Selection) -> windows::core::Result<Option<PathBuf>> {
    let export = matches!(kind, Selection::Export);
    let folder = matches!(kind, Selection::Folder);
    let media = matches!(kind, Selection::Media);
    let program = matches!(kind, Selection::Executable);
    in_sta(|| unsafe {
        let dialog: IFileDialog = CoCreateInstance(
            if export {
                &FileSaveDialog
            } else {
                &FileOpenDialog
            },
            None,
            CLSCTX_INPROC_SERVER,
        )?;
        let (name, pattern, ext) = if media {
            (
                w!("桌面背景 · 图片、动图、视频"),
                w!("*.png;*.jpg;*.jpeg;*.webp;*.bmp;*.gif;*.mp4;*.m4v;*.webm;*.mov"),
                w!("png"),
            )
        } else if program {
            (w!("Windows 应用程序"), w!("*.exe"), w!("exe"))
        } else {
            (w!("Aether 配置"), w!("*.json"), w!("json"))
        };
        if folder {
            dialog.SetTitle(w!("添加文件搜索目录"))?;
        } else {
            dialog.SetFileTypes(&[Common::COMDLG_FILTERSPEC {
                pszName: name,
                pszSpec: pattern,
            }])?;
            if media {
                dialog.SetTitle(w!("选择 Aether 桌面背景 · 本地文件"))?;
            } else {
                dialog.SetDefaultExtension(ext)?;
            }
            if program {
                dialog.SetTitle(w!("添加程序 · 仅保存路径，不会立即运行"))?;
            }
        }
        dialog.SetOptions(
            (if folder {
                FOS_PICKFOLDERS
            } else {
                FILEOPENDIALOGOPTIONS(0)
            }) | FOS_FORCEFILESYSTEM
                | FOS_PATHMUSTEXIST
                | FOS_NOCHANGEDIR
                | FOS_DONTADDTORECENT
                | if export {
                    FOS_OVERWRITEPROMPT
                } else {
                    FOS_FILEMUSTEXIST
                },
        )?;
        if export {
            dialog.SetFileName(w!("Aether.json"))?;
        }
        if let Err(e) = dialog.Show(Some(owner)) {
            if e.code().0 as u32 == 0x800704c7 {
                return Ok(None);
            }
            return Err(e);
        }
        Ok(Some(PathBuf::from(take(
            dialog.GetResult()?.GetDisplayName(SIGDN_FILESYSPATH)?,
        ))))
    })
}
