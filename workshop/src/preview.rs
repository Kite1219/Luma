use crate::{
    image_util::{com_release, library_thumbnail, sh_create_mem_stream},
    library::WallpaperEntry,
    theme::{scale, to_wide},
};
use std::{
    ffi::c_void,
    path::{Path, PathBuf},
    ptr::{null, null_mut},
    sync::mpsc::{self, Receiver, TryRecvError},
};
use windows::Win32::Media::MediaFoundation::{
    IMFPMediaPlayer, MFPCreateMediaPlayer, MFP_MEDIAPLAYER_STATE_STOPPED, MFP_OPTION_NONE,
};
use windows_sys::Win32::{
    Foundation::*,
    Graphics::{Gdi::*, GdiPlus::*},
    System::LibraryLoader::GetModuleHandleW,
    UI::{HiDpi::GetDpiForWindow, WindowsAndMessaging::*},
};

const LIMIT: usize = 8 * 1024 * 1024;
// Never expose a cleared or partially decoded frame to the compositor.
struct FrameBuffer {
    dc: HDC,
    bitmap: HBITMAP,
    old: HGDIOBJ,
    width: i32,
    height: i32,
}
impl FrameBuffer {
    unsafe fn new(target: HDC, width: i32, height: i32) -> Option<Self> {
        if width <= 0 || height <= 0 {
            return None;
        }
        let dc = CreateCompatibleDC(target);
        if dc.is_null() {
            return None;
        }
        let bitmap = CreateCompatibleBitmap(target, width, height);
        if bitmap.is_null() {
            DeleteDC(dc);
            return None;
        }
        let old = SelectObject(dc, bitmap);
        if old.is_null() {
            DeleteObject(bitmap);
            DeleteDC(dc);
            return None;
        }
        Some(Self {
            dc,
            bitmap,
            old,
            width,
            height,
        })
    }
}
impl Drop for FrameBuffer {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.dc, self.old);
            DeleteObject(self.bitmap);
            DeleteDC(self.dc);
        }
    }
}
struct Picture {
    buffer: Option<FrameBuffer>,
    stream: *mut c_void,
    image: *mut GpImage,
    width: u32,
    height: u32,
    delays: Vec<u32>,
    index: usize,
}
impl Drop for Picture {
    fn drop(&mut self) {
        unsafe {
            GdipDisposeImage(self.image);
            com_release(self.stream);
        }
    }
}
impl Picture {
    unsafe fn decode(bytes: &[u8]) -> Option<Self> {
        if bytes.is_empty() || bytes.len() > LIMIT {
            return None;
        }
        let stream = sh_create_mem_stream(bytes);
        if stream.is_null() {
            return None;
        }
        let mut bitmap = null_mut();
        if GdipCreateBitmapFromStream(stream, &mut bitmap) != 0 || bitmap.is_null() {
            com_release(stream);
            return None;
        }
        Self::from_bitmap(bitmap, stream)
    }
    unsafe fn local(path: &Path) -> Option<Self> {
        let mut bitmap = null_mut();
        if GdipCreateBitmapFromFile(to_wide(&path.to_string_lossy()).as_ptr(), &mut bitmap) != 0
            || bitmap.is_null()
        {
            return None;
        }
        Self::from_bitmap(bitmap, null_mut())
    }
    unsafe fn local_shell(path: &Path, w: i32, h: i32) -> Option<Self> {
        let owned = library_thumbnail(path, w.max(160), h.max(90), 0xff101113)?;
        let mut gp = null_mut();
        if GdipCreateBitmapFromHBITMAP(owned.hbitmap, null_mut(), &mut gp) != 0 || gp.is_null() {
            return None;
        }
        Self::from_bitmap(gp, null_mut())
    }
    unsafe fn from_bitmap(bitmap: *mut GpBitmap, stream: *mut c_void) -> Option<Self> {
        let mut p = Self {
            buffer: None,
            stream,
            image: bitmap.cast(),
            width: 0,
            height: 0,
            delays: vec![],
            index: 0,
        };
        GdipGetImageWidth(p.image, &mut p.width);
        GdipGetImageHeight(p.image, &mut p.height);
        if p.width == 0 || p.height == 0 || p.width.saturating_mul(p.height) > 16_777_216 {
            return None;
        }
        let mut frames = 0;
        GdipImageGetFrameCount(p.image, &FrameDimensionTime, &mut frames);
        if (2..=2000).contains(&frames) {
            p.delays = vec![100; frames as usize];
            let mut size = 0;
            if GdipGetPropertyItemSize(p.image, PropertyTagFrameDelay, &mut size) == 0
                && (std::mem::size_of::<PropertyItem>() as u32..=65536).contains(&size)
            {
                let mut buf = vec![0usize; (size as usize).div_ceil(std::mem::size_of::<usize>())];
                let prop = buf.as_mut_ptr().cast::<PropertyItem>();
                if GdipGetPropertyItem(p.image, PropertyTagFrameDelay, size, prop) == 0
                    && (*prop).r#type == 4
                    && (*prop).length >= 4 * frames
                    && !(*prop).value.is_null()
                {
                    for (i, d) in p.delays.iter_mut().enumerate() {
                        *d = (*prop)
                            .value
                            .cast::<u32>()
                            .add(i)
                            .read_unaligned()
                            .saturating_mul(10)
                            .clamp(20, 60000);
                    }
                }
            }
        }
        Some(p)
    }
    unsafe fn paint(&mut self, dc: HDC, r: RECT) {
        if !self
            .buffer
            .as_ref()
            .is_some_and(|b| b.width == r.right && b.height == r.bottom)
        {
            self.buffer = FrameBuffer::new(dc, r.right, r.bottom);
        }
        let Some(buf) = &self.buffer else { return };
        let mut g = null_mut();
        if GdipCreateFromHDC(buf.dc, &mut g) != 0 {
            return;
        }
        let ratio = (r.right as f64 / self.width as f64).min(r.bottom as f64 / self.height as f64);
        let w = (self.width as f64 * ratio) as i32;
        let h = (self.height as f64 * ratio) as i32;
        let ok = GdipGraphicsClear(g, 0xff101113) == 0
            && GdipDrawImageRectI(g, self.image, (r.right - w) / 2, (r.bottom - h) / 2, w, h) == 0;
        GdipDeleteGraphics(g);
        if ok {
            BitBlt(dc, 0, 0, r.right, r.bottom, buf.dc, 0, 0, SRCCOPY);
        }
    }
}

struct Video(IMFPMediaPlayer);
impl Drop for Video {
    fn drop(&mut self) {
        unsafe {
            let _ = self.0.Shutdown();
        }
    }
}
unsafe fn movie(hwnd: HWND, path: &Path) -> Option<Video> {
    use std::os::windows::ffi::OsStrExt;
    let name: Vec<_> = path.as_os_str().encode_wide().chain([0]).collect();
    let mut player = None;
    MFPCreateMediaPlayer(
        windows::core::PCWSTR(name.as_ptr()),
        false,
        MFP_OPTION_NONE,
        None,
        Some(windows::Win32::Foundation::HWND(hwnd)),
        Some(&mut player),
    )
    .ok()?;
    let v = Video(player?);
    v.0.SetMute(true).ok()?;
    v.0.Play().ok()?;
    Some(v)
}
enum LoadResult {
    Bytes(Vec<u8>),
    LocalFile(PathBuf),
    None,
}
enum Media {
    Loading(Receiver<LoadResult>),
    Still(Picture),
    Local(Video),
    Failed(&'static str),
}
struct Popup {
    title: String,
    kind_hint: Option<String>,
    media: Media,
}
impl Popup {
    unsafe fn caption(&self, hwnd: HWND, label: &str) {
        SetWindowTextW(
            hwnd,
            to_wide(&format!("Luma   •   {label}   —   {}", self.title)).as_ptr(),
        );
    }
    unsafe fn tick(&mut self, hwnd: HWND) {
        match &mut self.media {
            Media::Loading(rx) => {
                let loaded = match rx.try_recv() {
                    Err(TryRecvError::Empty) => return,
                    Result::Ok(res) => res,
                    Err(_) => LoadResult::None,
                };
                KillTimer(hwnd, 1);
                let picture = match loaded {
                    LoadResult::Bytes(bytes) => Picture::decode(&bytes),
                    LoadResult::LocalFile(path) => Picture::local(&path).or_else(|| {
                        let mut cr = std::mem::zeroed::<RECT>();
                        GetClientRect(hwnd, &mut cr);
                        Picture::local_shell(&path, cr.right, cr.bottom)
                    }),
                    LoadResult::None => None,
                };
                if let Some(p) = picture {
                    let prefix = match self.kind_hint.as_deref() {
                        Some("scene") => "Scene preview",
                        Some("web") => "Web preview",
                        _ => "",
                    };
                    if p.delays.is_empty() {
                        let label = if prefix.is_empty() {
                            "Still preview only".to_string()
                        } else {
                            format!("{prefix} (still)")
                        };
                        self.caption(hwnd, &label);
                    } else {
                        let label = if prefix.is_empty() {
                            "Animated preview".to_string()
                        } else {
                            format!("{prefix} (animated)")
                        };
                        self.caption(hwnd, &label);
                        SetTimer(hwnd, 1, p.delays[0], None);
                    }
                    self.media = Media::Still(p);
                } else {
                    let msg = match self.kind_hint.as_deref() {
                        Some("scene") => "No preview image available for this Scene project",
                        Some("web") => "No preview image available for this Web project",
                        _ => "No playable preview available",
                    };
                    self.caption(hwnd, "Preview unavailable");
                    self.media = Media::Failed(msg);
                }
                InvalidateRect(hwnd, null(), 1);
            }
            Media::Still(p) if !p.delays.is_empty() => {
                p.index = (p.index + 1) % p.delays.len();
                if GdipImageSelectActiveFrame(p.image, &FrameDimensionTime, p.index as u32) != 0 {
                    return;
                }
                SetTimer(hwnd, 1, p.delays[p.index], None);
                InvalidateRect(hwnd, null(), 0);
            }
            Media::Local(v) => {
                if v.0.GetState().ok() == Some(MFP_MEDIAPLAYER_STATE_STOPPED) {
                    let _ = v.0.Play();
                }
            }
            _ => {}
        }
    }
}
unsafe extern "system" fn proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut Popup;
    if ptr.is_null() {
        return DefWindowProcW(hwnd, msg, w, l);
    }
    match msg {
        WM_KEYDOWN if w == 27 => {
            DestroyWindow(hwnd);
            0
        }
        WM_TIMER => {
            (*ptr).tick(hwnd);
            0
        }
        WM_SIZE => {
            InvalidateRect(hwnd, null(), 1);
            0
        }
        WM_PAINT => {
            let mut ps = std::mem::zeroed();
            let dc = BeginPaint(hwnd, &mut ps);
            let mut rect = std::mem::zeroed::<RECT>();
            GetClientRect(hwnd, &mut rect);
            match &mut (*ptr).media {
                Media::Still(p) => p.paint(dc, rect),
                Media::Local(v) => {
                    if v.0.UpdateVideo().is_err() {
                        FillRect(dc, &rect, GetStockObject(BLACK_BRUSH) as _);
                    }
                }
                other => {
                    FillRect(dc, &rect, GetStockObject(BLACK_BRUSH) as _);
                    SetBkMode(dc, TRANSPARENT as _);
                    SetTextColor(dc, 0xeeeeee);
                    let label = to_wide(match other {
                        Media::Failed(msg) => msg,
                        _ => "Loading preview…",
                    });
                    DrawTextW(
                        dc,
                        label.as_ptr(),
                        -1,
                        &mut rect,
                        DT_CENTER | DT_VCENTER | DT_SINGLELINE,
                    );
                }
            }
            EndPaint(hwnd, &ps);
            0
        }
        WM_ERASEBKGND => 1,
        WM_DESTROY => {
            KillTimer(hwnd, 1);
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
            drop(Box::from_raw(ptr));
            0
        }
        _ => DefWindowProcW(hwnd, msg, w, l),
    }
}
pub unsafe fn close(owner: HWND) {
    let class = to_wide("LumaPreview");
    let old = FindWindowW(class.as_ptr(), null());
    if !old.is_null() && GetWindow(old, GW_OWNER) == owner {
        DestroyWindow(old);
    }
}

pub unsafe fn open(owner: HWND, title: &str, preview_url: &str, local: Option<&WallpaperEntry>) {
    close(owner);
    let class = to_wide("LumaPreview");
    let instance = GetModuleHandleW(null());
    let wc = WNDCLASSW {
        hInstance: instance,
        lpszClassName: class.as_ptr(),
        lpfnWndProc: Some(proc),
        hCursor: LoadCursorW(null_mut(), IDC_ARROW),
        ..std::mem::zeroed()
    };
    RegisterClassW(&wc);
    let dpi = {
        let d = GetDpiForWindow(owner);
        if d == 0 {
            96
        } else {
            d
        }
    };
    let mut r = std::mem::zeroed::<RECT>();
    GetWindowRect(owner, &mut r);
    let mut work = RECT {
        left: 0,
        top: 0,
        right: 1920,
        bottom: 1040,
    };
    let hmon = MonitorFromWindow(owner, MONITOR_DEFAULTTONEAREST);
    if !hmon.is_null() {
        let mut mi: MONITORINFO = std::mem::zeroed();
        mi.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
        if GetMonitorInfoW(hmon, &mut mi) != 0 {
            work = mi.rcWork;
        }
    }
    let work_w = (work.right - work.left).max(scale(380, dpi));
    let work_h = (work.bottom - work.top).max(scale(260, dpi));
    let min_w = scale(380, dpi);
    let max_w = scale(820, dpi).min(work_w - scale(24, dpi)).max(min_w);
    let caption_h = scale(38, dpi);
    let width = (r.right - r.left - scale(80, dpi))
        .clamp(min_w, max_w)
        .min((((r.bottom - r.top - scale(100, dpi)).max(240)) * 16 / 9).max(min_w));
    let height = (width * 9 / 16 + caption_h).min(work_h);
    let x = ((r.left + r.right - width) / 2).clamp(work.left, (work.right - width).max(work.left));
    let y = ((r.top + r.bottom - height) / 2).clamp(work.top, (work.bottom - height).max(work.top));
    let hwnd = CreateWindowExW(
        WS_EX_TOOLWINDOW,
        class.as_ptr(),
        to_wide("Luma   •   Loading preview…").as_ptr(),
        WS_OVERLAPPEDWINDOW,
        x,
        y,
        width,
        height,
        owner,
        null_mut(),
        instance,
        null_mut(),
    );
    if hwnd.is_null() {
        return;
    }
    windows_sys::Win32::Graphics::Dwm::DwmSetWindowAttribute(hwnd, 20, &1i32 as *const _ as _, 4);
    let (tx, rx) = mpsc::sync_channel(1);
    let kind_hint = local.map(|e| e.wallpaper_type.to_ascii_lowercase());
    let mut popup = Box::new(Popup {
        title: title.to_owned(),
        kind_hint: kind_hint.clone(),
        media: Media::Loading(rx),
    });
    let file = local.and_then(|e| e.main_file.as_deref());
    let ext = file
        .and_then(Path::extension)
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let video = if matches!(
        ext.as_str(),
        "mp4" | "m4v" | "mov" | "webm" | "mkv" | "wmv" | "avi" | "mpg" | "mpeg" | "ts" | "m2ts"
            | "flv" | "ogv"
    ) {
        file.and_then(|path| movie(hwnd, path))
    } else {
        None
    };
    if let Some(v) = video {
        popup.caption(hwnd, "Local video · muted");
        popup.media = Media::Local(v);
        SetTimer(hwnd, 1, 400, None);
    } else if let Some(p) = file
        .filter(|_| matches!(ext.as_str(), "gif" | "png" | "jpg" | "jpeg" | "bmp" | "webp"))
        .and_then(|path| {
            Picture::local(path).or_else(|| {
                if ext == "webp" {
                    Picture::local_shell(path, width, height - caption_h)
                } else {
                    None
                }
            })
        })
    {
        if let Some(first) = p.delays.first() {
            popup.caption(hwnd, "Animated preview");
            SetTimer(hwnd, 1, *first, None);
        } else if ext == "webp" {
            popup.caption(hwnd, "Still preview (WebP)");
        } else {
            popup.caption(hwnd, "Still image");
        }
        popup.media = Media::Still(p);
    } else {
        let path = if ext == "gif" {
            None
        } else {
            local.and_then(|e| e.preview_file.clone())
        };
        if path.is_none() && preview_url.is_empty() {
            let msg = match kind_hint.as_deref() {
                Some("scene") => "No preview image available for this Scene project",
                Some("web") => "No preview image available for this Web project",
                _ => "No playable preview available",
            };
            popup.caption(hwnd, "Preview unavailable");
            popup.media = Media::Failed(msg);
        } else {
            let url = preview_url.to_owned();
            std::thread::spawn(move || {
                let res = if let Some(p) = path {
                    let is_webp = p
                        .extension()
                        .and_then(|e| e.to_str())
                        .is_some_and(|e| e.eq_ignore_ascii_case("webp"));
                    if !is_webp && p.metadata().is_ok_and(|m| m.len() <= LIMIT as u64) {
                        if let Result::Ok(bytes) = std::fs::read(&p) {
                            LoadResult::Bytes(bytes)
                        } else {
                            LoadResult::LocalFile(p)
                        }
                    } else {
                        LoadResult::LocalFile(p)
                    }
                } else if !url.is_empty() {
                    match crate::steam_api::download_bytes(&url, LIMIT) {
                        Result::Ok(bytes) => LoadResult::Bytes(bytes),
                        Err(_) => LoadResult::None,
                    }
                } else {
                    LoadResult::None
                };
                let _ = tx.send(res);
            });
            SetTimer(hwnd, 1, 40, None);
        }
    }
    SetWindowLongPtrW(hwnd, GWLP_USERDATA, Box::into_raw(popup) as _);
    ShowWindow(hwnd, SW_SHOW);
    windows_sys::Win32::UI::Input::KeyboardAndMouse::SetFocus(hwnd);
    UpdateWindow(hwnd);
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn distinguishes_still_and_timed_frames() {
        let _guard = crate::image_util::GdiPlusGuard::init().unwrap();
        let mut gif = b"GIF89a\x01\0\x01\0\x80\0\0\0\0\0\xff\xff\xff".to_vec();
        for (i, pixel) in [0x44, 0x4c].into_iter().enumerate() {
            gif.extend_from_slice(&[0x21, 0xf9, 4, 0, 5 + i as u8, 0, 0, 0]);
            gif.extend_from_slice(b",\0\0\0\0\x01\0\x01\0\0");
            gif.extend_from_slice(&[2, 2, pixel, 1, 0, b';']);
            let image = unsafe { Picture::decode(&gif) }.unwrap();
            if i == 0 {
                assert!(image.delays.is_empty());
            } else {
                assert_eq!(image.delays, [50, 60]);
            }
            gif.pop();
        }
        assert!(unsafe { Picture::decode(b"invalid") }.is_none());
    }
}
