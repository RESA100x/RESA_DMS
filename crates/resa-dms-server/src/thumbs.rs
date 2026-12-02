//! Small, cached thumbnails for the picture grid.
//!
//! The grid used to point `<img>` at the original file through the asset
//! protocol, so a page of 20-megapixel photos made the webview decode hundreds
//! of full-size bitmaps at once and the window froze. Here the server asks
//! Windows for a 256-pixel preview (the same one Explorer shows), encodes it as
//! PNG once, and keeps it in memory. A grid card is then a few dozen kilobytes
//! instead of tens of megabytes.

use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use axum::body::Body;
use axum::extract::Query;
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};
use serde::Deserialize;
use tokio::sync::Semaphore;

use crate::error::ApiError;

/// The size the grid asks for; large enough to look sharp in a card.
const DEFAULT_SIZE: u32 = 256;
const MIN_SIZE: u32 = 48;
const MAX_SIZE: u32 = 512;

/// How long a rendered thumbnail stays usable before it is rebuilt.
const CACHE_TTL: Duration = Duration::from_secs(600);
/// Upper bound on cached thumbnails; the oldest are evicted first.
const CACHE_LIMIT: usize = 600;
/// Shell thumbnail extraction is heavy; a handful at a time is plenty and
/// keeps the UI responsive while a page of pictures loads.
const MAX_CONCURRENT: usize = 4;

#[derive(Debug, Deserialize)]
pub struct ThumbQuery {
    pub path: String,
    pub size: Option<u32>,
}

type Cache = Mutex<HashMap<String, (Instant, Arc<Vec<u8>>)>>;

fn cache() -> &'static Cache {
    static CACHE: OnceLock<Cache> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn semaphore() -> &'static Semaphore {
    static SEM: OnceLock<Semaphore> = OnceLock::new();
    SEM.get_or_init(|| Semaphore::new(MAX_CONCURRENT))
}

fn cache_get(key: &str) -> Option<Arc<Vec<u8>>> {
    let mut guard = cache().lock().ok()?;
    let (at, bytes) = guard.get(key)?;
    if at.elapsed() > CACHE_TTL {
        guard.remove(key);
        return None;
    }
    Some(bytes.clone())
}

fn cache_put(key: String, bytes: Arc<Vec<u8>>) {
    let Ok(mut guard) = cache().lock() else {
        return;
    };
    if guard.len() >= CACHE_LIMIT {
        let oldest = guard
            .iter()
            .min_by_key(|(_, (at, _))| *at)
            .map(|(key, _)| key.clone());
        if let Some(oldest) = oldest {
            guard.remove(&oldest);
        }
    }
    guard.insert(key, (Instant::now(), bytes));
}

/// `GET /index/thumb?path=…&size=256`
///
/// No `Principal`: a browser `<img>` cannot send the identity header, and the
/// endpoint only reads a file the local user already owns.
pub async fn thumb(Query(query): Query<ThumbQuery>) -> Result<Response, ApiError> {
    let path = query.path.trim().to_string();
    if path.is_empty() {
        return Err(ApiError::BadRequest("path is required".into()));
    }
    if !Path::new(&path).is_absolute() {
        return Err(ApiError::BadRequest(format!(
            "not an absolute path: {path}"
        )));
    }
    let size = query.size.unwrap_or(DEFAULT_SIZE).clamp(MIN_SIZE, MAX_SIZE);

    let meta = tokio::fs::metadata(&path)
        .await
        .map_err(|_| ApiError::NotFound("فایل روی دیسک پیدا نشد".into()))?;
    if !meta.is_file() {
        return Err(ApiError::NotFound("مسیر یک فایل نیست".into()));
    }
    let modified = meta
        .modified()
        .ok()
        .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|since| since.as_secs())
        .unwrap_or(0);

    let key = format!("{path}|{modified}|{size}");
    if let Some(bytes) = cache_get(&key) {
        return Ok(png_response(bytes));
    }

    let permit = semaphore()
        .acquire()
        .await
        .map_err(|error| ApiError::Internal(error.to_string()))?;
    // Another request may have finished this file while we waited.
    if let Some(bytes) = cache_get(&key) {
        drop(permit);
        return Ok(png_response(bytes));
    }

    let target = path.clone();
    let rendered = tokio::task::spawn_blocking(move || render_thumbnail(&target, size))
        .await
        .map_err(|error| ApiError::Internal(error.to_string()))?;
    drop(permit);

    let bytes = Arc::new(rendered.map_err(ApiError::Internal)?);
    cache_put(key, bytes.clone());
    Ok(png_response(bytes))
}

fn png_response(bytes: Arc<Vec<u8>>) -> Response {
    (
        StatusCode::OK,
        [
            (header::CONTENT_TYPE, "image/png"),
            (header::CACHE_CONTROL, "public, max-age=3600"),
        ],
        Body::from(bytes.as_ref().clone()),
    )
        .into_response()
}

/// Ask the shell for a preview and turn it into a PNG.
fn render_thumbnail(path: &str, size: u32) -> Result<Vec<u8>, String> {
    let (width, height, rgba) = shell_thumbnail(path, size)?;
    encode_png(width, height, &rgba)
}

fn encode_png(width: u32, height: u32, rgba: &[u8]) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut out, width, height);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder.write_header().map_err(|error| error.to_string())?;
        writer
            .write_image_data(rgba)
            .map_err(|error| error.to_string())?;
    }
    Ok(out)
}

#[cfg(windows)]
fn shell_thumbnail(path: &str, size: u32) -> Result<(u32, u32, Vec<u8>), String> {
    win::thumbnail(path, size)
}

#[cfg(not(windows))]
fn shell_thumbnail(_path: &str, _size: u32) -> Result<(u32, u32, Vec<u8>), String> {
    Err("thumbnails are only available on Windows".into())
}

#[cfg(windows)]
mod win {
    use std::ffi::{OsStr, c_void};
    use std::mem::size_of;
    use std::os::windows::ffi::OsStrExt as _;
    use std::ptr;

    /// `SIIGBF_BIGGERSIZEOK`
    const SIIGBF_BIGGERSIZEOK: u32 = 0x0000_0001;
    /// `SIIGBF_THUMBNAILONLY` — never fall back to a generic file icon.
    const SIIGBF_THUMBNAILONLY: u32 = 0x0000_0008;

    const COINIT_APARTMENTTHREADED: u32 = 0x2;
    const BI_RGB: u32 = 0;
    const DIB_RGB_COLORS: u32 = 0;

    #[repr(C)]
    pub struct Guid {
        data1: u32,
        data2: u16,
        data3: u16,
        data4: [u8; 8],
    }

    /// `{bcc18b79-ba16-442f-80c4-8a59c30c463b}`
    const IID_ISHELL_ITEM_IMAGE_FACTORY: Guid = Guid {
        data1: 0xbcc1_8b79,
        data2: 0xba16,
        data3: 0x442f,
        data4: [0x80, 0xc4, 0x8a, 0x59, 0xc3, 0x0c, 0x46, 0x3b],
    };

    #[repr(C)]
    struct Size {
        cx: i32,
        cy: i32,
    }

    /// `IUnknown` + `IShellItemImageFactory` vtable.
    #[repr(C)]
    struct ImageFactoryVtbl {
        query_interface:
            unsafe extern "system" fn(*mut c_void, *const Guid, *mut *mut c_void) -> i32,
        add_ref: unsafe extern "system" fn(*mut c_void) -> u32,
        release: unsafe extern "system" fn(*mut c_void) -> u32,
        get_image: unsafe extern "system" fn(*mut c_void, Size, u32, *mut *mut c_void) -> i32,
    }

    #[repr(C)]
    struct Bitmap {
        bm_type: i32,
        bm_width: i32,
        bm_height: i32,
        bm_width_bytes: i32,
        bm_planes: u16,
        bm_bits_pixel: u16,
        bm_bits: *mut c_void,
    }

    #[repr(C)]
    struct BitmapInfoHeader {
        bi_size: u32,
        bi_width: i32,
        bi_height: i32,
        bi_planes: u16,
        bi_bit_count: u16,
        bi_compression: u32,
        bi_size_image: u32,
        bi_x_pels_per_meter: i32,
        bi_y_pels_per_meter: i32,
        bi_clr_used: u32,
        bi_clr_important: u32,
    }

    #[repr(C)]
    struct BitmapInfo {
        header: BitmapInfoHeader,
        colors: [u32; 1],
    }

    #[link(name = "ole32")]
    unsafe extern "system" {
        fn CoInitializeEx(reserved: *mut c_void, coinit: u32) -> i32;
        fn CoUninitialize();
    }

    #[link(name = "shell32")]
    unsafe extern "system" {
        fn SHCreateItemFromParsingName(
            path: *const u16,
            bind_ctx: *mut c_void,
            riid: *const Guid,
            out: *mut *mut c_void,
        ) -> i32;
    }

    #[link(name = "gdi32")]
    unsafe extern "system" {
        fn GetObjectW(object: *mut c_void, size: i32, out: *mut c_void) -> i32;
        fn GetDIBits(
            hdc: *mut c_void,
            bitmap: *mut c_void,
            start: u32,
            lines: u32,
            bits: *mut c_void,
            info: *mut BitmapInfo,
            usage: u32,
        ) -> i32;
        fn DeleteObject(object: *mut c_void) -> i32;
    }

    #[link(name = "user32")]
    unsafe extern "system" {
        fn GetDC(hwnd: *mut c_void) -> *mut c_void;
        fn ReleaseDC(hwnd: *mut c_void, hdc: *mut c_void) -> i32;
    }

    pub fn thumbnail(path: &str, size: u32) -> Result<(u32, u32, Vec<u8>), String> {
        // SAFETY: every call below is a plain Win32/COM call with pointers to
        // values that outlive it; the bitmap is released on every path.
        unsafe {
            let hr = CoInitializeEx(ptr::null_mut(), COINIT_APARTMENTTHREADED);
            // `RPC_E_CHANGED_MODE` means COM is already up with another model;
            // shell calls still work, we just must not uninitialize it.
            let owns_com = hr >= 0;
            let result = render(path, size);
            if owns_com {
                CoUninitialize();
            }
            result
        }
    }

    fn render(path: &str, size: u32) -> Result<(u32, u32, Vec<u8>), String> {
        // SAFETY: `wide` outlives the call, the factory is released below, and
        // the bitmap is deleted after `read_bitmap` copies its pixels out.
        unsafe {
            let mut wide: Vec<u16> = OsStr::new(path).encode_wide().collect();
            wide.push(0);

            let mut factory: *mut c_void = ptr::null_mut();
            let hr = SHCreateItemFromParsingName(
                wide.as_ptr(),
                ptr::null_mut(),
                &IID_ISHELL_ITEM_IMAGE_FACTORY,
                &mut factory,
            );
            if hr < 0 || factory.is_null() {
                return Err(format!(
                    "SHCreateItemFromParsingName failed: 0x{:08x}",
                    hr as u32
                ));
            }

            let vtable = *(factory as *const *const ImageFactoryVtbl);
            let get_image = (*vtable).get_image;
            let release = (*vtable).release;

            let mut bitmap: *mut c_void = ptr::null_mut();
            let hr = get_image(
                factory,
                Size {
                    cx: size as i32,
                    cy: size as i32,
                },
                SIIGBF_THUMBNAILONLY | SIIGBF_BIGGERSIZEOK,
                &mut bitmap,
            );
            release(factory);

            if hr < 0 || bitmap.is_null() {
                return Err(format!("GetImage failed: 0x{:08x}", hr as u32));
            }
            let outcome = read_bitmap(bitmap);
            DeleteObject(bitmap);
            outcome
        }
    }

    fn read_bitmap(bitmap: *mut c_void) -> Result<(u32, u32, Vec<u8>), String> {
        // SAFETY: `bitmap` is a live HBITMAP owned by the caller; the buffer
        // and DIB header are sized from the bitmap's own dimensions.
        unsafe {
            let mut header: Bitmap = std::mem::zeroed();
            let got = GetObjectW(
                bitmap,
                size_of::<Bitmap>() as i32,
                &mut header as *mut Bitmap as *mut c_void,
            );
            if got == 0 {
                return Err("GetObjectW failed".into());
            }
            let (width, height) = (header.bm_width, header.bm_height);
            if width <= 0 || height <= 0 {
                return Err("empty bitmap".into());
            }

            let mut info: BitmapInfo = std::mem::zeroed();
            info.header.bi_size = size_of::<BitmapInfoHeader>() as u32;
            info.header.bi_width = width;
            // Negative height asks for a top-down buffer, which matches the PNG
            // row order and saves a flip.
            info.header.bi_height = -height;
            info.header.bi_planes = 1;
            info.header.bi_bit_count = 32;
            info.header.bi_compression = BI_RGB;

            let mut buffer = vec![0u8; width as usize * height as usize * 4];
            let hdc = GetDC(ptr::null_mut());
            if hdc.is_null() {
                return Err("GetDC failed".into());
            }
            let lines = GetDIBits(
                hdc,
                bitmap,
                0,
                height as u32,
                buffer.as_mut_ptr() as *mut c_void,
                &mut info,
                DIB_RGB_COLORS,
            );
            ReleaseDC(ptr::null_mut(), hdc);
            if lines == 0 {
                return Err("GetDIBits failed".into());
            }

            // GDI hands back BGRA; the shell often leaves alpha at zero for opaque
            // pictures, so only keep it when at least one pixel actually uses it.
            let (pixels, _) = buffer.as_chunks_mut::<4>();
            let mut has_alpha = false;
            for pixel in pixels.iter_mut() {
                pixel.swap(0, 2);
                if pixel[3] != 0 {
                    has_alpha = true;
                }
            }
            if !has_alpha {
                for pixel in pixels.iter_mut() {
                    pixel[3] = 255;
                }
            }

            Ok((width as u32, height as u32, buffer))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::encode_png;

    #[test]
    fn encodes_a_valid_png() {
        let rgba = vec![255u8; 4 * 4 * 4];
        let png = encode_png(4, 4, &rgba).expect("encode");
        assert_eq!(&png[..8], b"\x89PNG\r\n\x1a\n");
        // IHDR width/height are big-endian at bytes 16..24.
        assert_eq!(&png[16..20], &4u32.to_be_bytes());
        assert_eq!(&png[20..24], &4u32.to_be_bytes());
    }

    /// The real Windows path: a picture on disk becomes a PNG preview.
    #[cfg(windows)]
    #[test]
    fn renders_a_preview_for_a_real_picture() {
        let folder = std::env::temp_dir().join(format!("resa-dms-thumb-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&folder).expect("create the scratch folder");
        let file = folder.join("sample.png");

        // A 64x64 solid red image, written with our own encoder.
        let rgba = [255u8, 0, 0, 255].repeat(64 * 64);
        let png = encode_png(64, 64, &rgba).expect("encode the source picture");
        std::fs::write(&file, png).expect("write the source picture");

        let path = file.to_string_lossy().to_string();
        let preview = super::render_thumbnail(&path, 128).expect("render a preview");
        assert_eq!(&preview[..8], b"\x89PNG\r\n\x1a\n");

        let _ = std::fs::remove_dir_all(&folder);
    }
}
