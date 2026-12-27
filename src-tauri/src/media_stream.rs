//! Bounded responses for the wallpaper WebView's local media protocol.
//! Only the caller resolves the opaque URL to an approved path. The request
//! URI, query string and headers are never interpreted as filesystem paths.
use std::{
    fs::File,
    io::{Read, Seek, SeekFrom},
    path::{Component, Path, Prefix},
};
use tauri::http::{Method, Request, Response, StatusCode, header::*};

const VIDEO_CHUNK: u64 = 2 * 1024 * 1024;
const IMAGE_LIMIT: u64 = 64 * 1024 * 1024;
const METHODS: &str = "GET, HEAD, OPTIONS";

fn media_type(path: &Path) -> Option<&'static str> {
    // Reject UNC, device namespaces and NTFS alternate data streams.
    for part in path.components() {
        match part {
            Component::Prefix(p)
                if !matches!(p.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_)) =>
            {
                return None;
            }
            Component::Normal(n) if n.to_string_lossy().contains(':') => return None,
            _ => {}
        }
    }
    match path.extension()?.to_str()?.to_ascii_lowercase().as_str() {
        "png" => Some("image/png"),
        "jpg" | "jpeg" => Some("image/jpeg"),
        "webp" => Some("image/webp"),
        "bmp" => Some("image/bmp"),
        "gif" => Some("image/gif"),
        "mp4" | "m4v" => Some("video/mp4"),
        "mov" => Some("video/quicktime"),
        "webm" => Some("video/webm"),
        _ => None,
    }
}

// Check the same open handle used for the response. An extension alone
// cannot authorize a renamed executable, web page or SVG document.
fn signature(mime: &str, bytes: &[u8], size: u64) -> bool {
    match mime {
        "image/png" => bytes.starts_with(b"\x89PNG\r\n\x1a\n"),
        "image/jpeg" => bytes.starts_with(b"\xff\xd8\xff"),
        "image/webp" => bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP"),
        "image/bmp" => bytes.starts_with(b"BM"),
        "image/gif" => bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a"),
        "video/webm" => bytes.starts_with(b"\x1a\x45\xdf\xa3"),
        "video/mp4" | "video/quicktime" if bytes.len() >= 8 => {
            let atom = u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]) as u64;
            !bytes.starts_with(b"MZ")
                && !bytes.starts_with(b"<")
                && (atom <= 1 || (8..=size).contains(&atom))
                && matches!(
                    &bytes[4..8],
                    b"ftyp" | b"moov" | b"mdat" | b"free" | b"wide" | b"skip" | b"pnot" | b"styp"
                )
        }
        _ => false,
    }
}

#[derive(Debug, PartialEq)]
struct Span {
    start: u64,
    len: u64,
    partial: bool,
}

fn number(s: &str) -> Option<u64> {
    if s.is_empty() || !s.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    s.parse().ok()
}

// One contiguous range per request. Internally use lengths to avoid an
// overflowing end + 1 if a client supplies the maximum possible offset.
fn span(req: &Request<Vec<u8>>, size: u64, video: bool) -> Option<Span> {
    if size == 0 {
        return None;
    }
    let limit = if video { VIDEO_CHUNK } else { IMAGE_LIMIT };
    let mut ranges = req.headers().get_all(RANGE).iter();
    let Some(header) = ranges.next() else {
        let len = if req.method() == Method::HEAD {
            size
        } else {
            size.min(limit)
        };
        return Some(Span {
            start: 0,
            len,
            partial: len < size,
        });
    };
    if ranges.next().is_some() {
        return None;
    }
    let (unit, bytes) = header.to_str().ok()?.trim().split_once('=')?;
    if !unit.eq_ignore_ascii_case("bytes") {
        return None;
    }
    let (a, b) = bytes.split_once('-')?;
    let (start, len) = if a.is_empty() {
        let suffix = number(b)?.min(size).min(limit);
        (size - suffix, suffix)
    } else {
        let start = number(a)?;
        if start >= size {
            return None;
        }
        let end = if b.is_empty() {
            size - 1
        } else {
            number(b)?.min(size - 1)
        };
        (start, (end.checked_sub(start)? + 1).min(limit))
    };
    (len > 0).then_some(Span {
        start,
        len,
        partial: true,
    })
}

fn empty(status: StatusCode) -> Response<Vec<u8>> {
    let mut r = Response::new(Vec::new());
    *r.status_mut() = status;
    if status != StatusCode::NO_CONTENT {
        r.headers_mut()
            .insert(CONTENT_LENGTH, HeaderValue::from_static("0"));
    }
    r
}

fn read_media(path: &Path, req: &Request<Vec<u8>>) -> Response<Vec<u8>> {
    if req.method() == Method::OPTIONS {
        let mut r = empty(StatusCode::NO_CONTENT);
        r.headers_mut().insert(
            ACCESS_CONTROL_ALLOW_METHODS,
            HeaderValue::from_static(METHODS),
        );
        r.headers_mut().insert(
            ACCESS_CONTROL_ALLOW_HEADERS,
            HeaderValue::from_static("Range"),
        );
        return r;
    }
    if req.method() != Method::GET && req.method() != Method::HEAD {
        let mut r = empty(StatusCode::METHOD_NOT_ALLOWED);
        r.headers_mut()
            .insert(ALLOW, HeaderValue::from_static(METHODS));
        return r;
    }
    let Some(mime) = media_type(path) else {
        return empty(StatusCode::UNSUPPORTED_MEDIA_TYPE);
    };
    let Ok(mut file) = File::open(path) else {
        return empty(StatusCode::NOT_FOUND);
    };
    let Ok(info) = file.metadata() else {
        return empty(StatusCode::NOT_FOUND);
    };
    if !info.is_file() {
        return empty(StatusCode::NOT_FOUND);
    }
    let size = info.len();
    let video = mime.starts_with("video/");
    if !video && size > IMAGE_LIMIT {
        return empty(StatusCode::PAYLOAD_TOO_LARGE);
    }
    let mut head = [0u8; 12];
    let head = &mut head[..size.min(12) as usize];
    if file.read_exact(head).is_err() {
        return empty(StatusCode::INTERNAL_SERVER_ERROR);
    }
    if size > 0 && !signature(mime, head, size) {
        return empty(StatusCode::UNSUPPORTED_MEDIA_TYPE);
    }
    let Some(Span {
        start,
        len,
        partial,
    }) = span(req, size, video)
    else {
        let mut r = empty(StatusCode::RANGE_NOT_SATISFIABLE);
        r.headers_mut()
            .insert(ACCEPT_RANGES, HeaderValue::from_static("bytes"));
        r.headers_mut().insert(
            CONTENT_RANGE,
            format!("bytes */{size}").parse().expect("numeric range"),
        );
        return r;
    };
    let mut body = Vec::new();
    if req.method() == Method::GET {
        // No mmap or whole-file read. Concurrent truncation fails the
        // request rather than returning a shorter body with stale headers.
        if file.seek(SeekFrom::Start(start)).is_err()
            || body.try_reserve_exact(len as usize).is_err()
        {
            return empty(StatusCode::INTERNAL_SERVER_ERROR);
        }
        body.resize(len as usize, 0);
        if file.read_exact(&mut body).is_err() {
            return empty(StatusCode::INTERNAL_SERVER_ERROR);
        }
    }
    let mut r = Response::new(body);
    if partial {
        *r.status_mut() = StatusCode::PARTIAL_CONTENT;
        let end = start + (len - 1);
        r.headers_mut().insert(
            CONTENT_RANGE,
            format!("bytes {start}-{end}/{size}")
                .parse()
                .expect("numeric range"),
        );
    }
    r.headers_mut()
        .insert(CONTENT_TYPE, HeaderValue::from_static(mime));
    r.headers_mut()
        .insert(CONTENT_LENGTH, HeaderValue::from(len));
    r.headers_mut()
        .insert(ACCEPT_RANGES, HeaderValue::from_static("bytes"));
    r
}

pub fn serve(path: &Path, request: &Request<Vec<u8>>) -> Response<Vec<u8>> {
    let mut origins = request.headers().get_all(ORIGIN).iter();
    let origin = origins.next();
    if origins.next().is_some()
        || origin.is_some_and(|v| {
            !matches!(
                v.as_bytes(),
                b"http://tauri.localhost" | b"http://aether-wall.localhost"
            )
        })
    {
        return empty(StatusCode::FORBIDDEN);
    }
    let mut response = read_media(path, request);
    let h = response.headers_mut();
    h.insert(VARY, HeaderValue::from_static("Origin"));
    h.insert(CACHE_CONTROL, HeaderValue::from_static("private, no-store"));
    h.insert(X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
    if let Some(value) = origin {
        h.insert(ACCESS_CONTROL_ALLOW_ORIGIN, value.clone());
        h.insert(
            ACCESS_CONTROL_EXPOSE_HEADERS,
            HeaderValue::from_static("Accept-Ranges, Content-Range, Content-Length"),
        );
    }
    response
}

#[cfg(test)]
mod tests {
    use super::*;
    fn request(range: &str) -> Request<Vec<u8>> {
        Request::builder()
            .header(RANGE, range)
            .body(vec![])
            .unwrap()
    }
    #[test]
    fn range_boundaries() {
        for (range, start, len) in [
            ("bytes=0-0", 0, 1),
            ("BYTES=1-3", 1, 3),
            ("bytes=8-", 8, 2),
            ("bytes=9-9999", 9, 1),
            ("bytes=-3", 7, 3),
            ("bytes=-99", 0, 10),
            ("bytes=4-18446744073709551615", 4, 6),
        ] {
            assert_eq!(
                span(&request(range), 10, true),
                Some(Span {
                    start,
                    len,
                    partial: true
                })
            );
        }
        for invalid in [
            "bytes=10-",
            "bytes=5-2",
            "bytes=-0",
            "bytes=-",
            "bits=1-5",
            "bytes=+3-5",
            "bytes=0-0,2-3",
            "bytes=18446744073709551616-",
        ] {
            assert!(span(&request(invalid), 10, true).is_none());
        }
        let mut multi = request("bytes=0-1");
        multi
            .headers_mut()
            .append(RANGE, HeaderValue::from_static("bytes=2-3"));
        assert!(span(&multi, 10, true).is_none());
        assert!(span(&request("bytes=0-"), 0, true).is_none());
    }
    #[test]
    fn video_reads_are_bounded_and_head_is_metadata_only() {
        let mut req = Request::new(Vec::new());
        let size = VIDEO_CHUNK * 10;
        assert_eq!(
            span(&req, size, true),
            Some(Span {
                start: 0,
                len: VIDEO_CHUNK,
                partial: true
            })
        );
        assert_eq!(
            span(&request("bytes=100-"), size, true).unwrap().len,
            VIDEO_CHUNK
        );
        assert_eq!(
            span(&request("bytes=-9999999"), size, true).unwrap().start,
            size - VIDEO_CHUNK
        );
        *req.method_mut() = Method::HEAD;
        assert_eq!(
            span(&req, size, true),
            Some(Span {
                start: 0,
                len: size,
                partial: false
            })
        );
    }
    #[test]
    fn allowlist_and_origin() {
        for bad in [
            "a.html",
            "a.exe",
            "a.SvG",
            "a.js",
            "bad.exe:b.jpg",
            r"\\host\share\a.png",
        ] {
            assert!(media_type(Path::new(bad)).is_none());
        }
        assert_eq!(media_type(Path::new("A.JPEG")), Some("image/jpeg"));
        assert_eq!(media_type(Path::new("B.mov")), Some("video/quicktime"));
        assert!(!signature("video/mp4", b"MZ\0\0ftyp1234", 20));
        assert!(!signature("image/png", b"<svg/>", 6));
        let req = Request::builder()
            .header(ORIGIN, "http://tauri.localhost.example")
            .body(vec![])
            .unwrap();
        assert_eq!(
            serve(Path::new("a.jpg"), &req).status(),
            StatusCode::FORBIDDEN
        );
    }
    #[test]
    fn local_http_contract() {
        let f = std::env::temp_dir().join(format!("aether-media-test-{}.webm", std::process::id()));
        let data = b"\x1a\x45\xdf\xa3abcd";
        std::fs::write(&f, data).unwrap();
        let mut req = request("bytes=4-6");
        req.headers_mut()
            .insert(ORIGIN, HeaderValue::from_static("http://tauri.localhost"));
        let r = serve(&f, &req);
        assert_eq!(r.status(), StatusCode::PARTIAL_CONTENT);
        assert_eq!(r.headers()[CONTENT_RANGE], "bytes 4-6/8");
        assert_eq!(r.headers()[CONTENT_LENGTH], "3");
        assert_eq!(r.headers()[CONTENT_TYPE], "video/webm");
        assert_eq!(
            r.headers()[ACCESS_CONTROL_ALLOW_ORIGIN],
            "http://tauri.localhost"
        );
        assert_eq!(r.body().as_slice(), b"abc");
        *req.method_mut() = Method::HEAD;
        let r = serve(&f, &req);
        assert_eq!(r.status(), StatusCode::PARTIAL_CONTENT);
        assert!(r.body().is_empty());
        assert_eq!(r.headers()[CONTENT_LENGTH], "3");
        let invalid = serve(&f, &request("bytes=8-"));
        assert_eq!(invalid.status(), StatusCode::RANGE_NOT_SATISFIABLE);
        assert_eq!(invalid.headers()[CONTENT_RANGE], "bytes */8");
        assert!(invalid.body().is_empty());
        std::fs::remove_file(f).unwrap();
    }
}
