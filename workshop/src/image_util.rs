use std::collections::VecDeque;
use std::ffi::c_void;
use std::path::Path;
use std::ptr::{null, null_mut};

use windows_sys::Win32::Graphics::Gdi::{
    CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, SelectObject, BITMAPINFO,
    BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS, HBITMAP, HDC,
};
use windows_sys::Win32::Graphics::GdiPlus::{
    GdipCreateBitmapFromFile, GdipCreateBitmapFromStream, GdipCreateFromHDC, GdipDeleteGraphics,
    GdipDisposeImage, GdipDrawImageRectRectI, GdipGetImageHeight, GdipGetImageWidth,
    GdipGraphicsClear, GdipSetInterpolationMode, GdipSetPixelOffsetMode, GdiplusShutdown,
    GdiplusStartup, GdiplusStartupInput, GpBitmap, GpGraphics, GpImage,
    InterpolationModeHighQualityBicubic, PixelOffsetModeHalf, UnitPixel,
};

pub(crate) unsafe fn sh_create_mem_stream(data: &[u8]) -> *mut c_void {
    use windows_sys::Win32::System::LibraryLoader::{
        GetModuleHandleA, GetProcAddress, LoadLibraryA,
    };
    type ShCreateMemStreamFn = unsafe extern "system" fn(*const u8, u32) -> *mut c_void;
    let mut hmod = GetModuleHandleA(b"shlwapi.dll\0".as_ptr());
    if hmod.is_null() {
        hmod = LoadLibraryA(b"shlwapi.dll\0".as_ptr());
    }
    if hmod.is_null() {
        return null_mut();
    }
    let Some(proc_fn) = GetProcAddress(hmod, b"SHCreateMemStream\0".as_ptr()) else {
        return null_mut();
    };
    let func: ShCreateMemStreamFn = std::mem::transmute(proc_fn);
    func(data.as_ptr(), data.len() as u32)
}

/// Calls IUnknown::Release on a raw COM interface pointer.
pub(crate) unsafe fn com_release(ptr: *mut c_void) {
    if ptr.is_null() {
        return;
    }
    let vtable = *(ptr as *const *const usize);
    let release_fn: extern "system" fn(*mut c_void) -> u32 = std::mem::transmute(*vtable.add(2));
    release_fn(ptr);
}

pub struct GdiPlusGuard {
    token: usize,
}

impl GdiPlusGuard {
    pub fn init() -> Option<Self> {
        let input = GdiplusStartupInput {
            GdiplusVersion: 1,
            DebugEventCallback: 0,
            SuppressBackgroundThread: 0,
            SuppressExternalCodecs: 0,
        };
        let mut token: usize = 0;
        let status = unsafe { GdiplusStartup(&mut token, &input, null_mut()) };
        if status == 0 {
            Some(Self { token })
        } else {
            None
        }
    }
}

impl Drop for GdiPlusGuard {
    fn drop(&mut self) {
        unsafe {
            GdiplusShutdown(self.token);
        }
    }
}

/// Owns a downscaled 32-bit HBITMAP thumbnail so decoded memory stays tiny.
pub struct OwnedBitmap {
    pub hbitmap: HBITMAP,
}

impl OwnedBitmap {
    pub fn is_valid(&self) -> bool {
        !self.hbitmap.is_null()
    }
}

impl Drop for OwnedBitmap {
    fn drop(&mut self) {
        if !self.hbitmap.is_null() {
            unsafe {
                DeleteObject(self.hbitmap as _);
            }
        }
    }
}

/// Bounded bitmap cache. The Workshop allocates one slot per current page item.
pub struct ThumbnailCache {
    max_entries: usize,
    entries: VecDeque<(String, OwnedBitmap)>,
}

impl ThumbnailCache {
    pub fn new(max_entries: usize) -> Self {
        Self {
            max_entries,
            entries: VecDeque::with_capacity(max_entries),
        }
    }

    pub fn get(&self, key: &str) -> Option<HBITMAP> {
        self.entries
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, bmp)| bmp.hbitmap)
    }

    pub fn insert(&mut self, key: String, bmp: OwnedBitmap) {
        if !bmp.is_valid() {
            return;
        }
        if let Some(pos) = self.entries.iter().position(|(k, _)| k == &key) {
            self.entries.remove(pos);
        }
        while self.entries.len() >= self.max_entries {
            self.entries.pop_front();
        }
        self.entries.push_back((key, bmp));
    }

    pub fn clear(&mut self) {
        self.entries.clear();
    }
}

/// Decodes JPEG/PNG/GIF/BMP bytes in memory and immediately downscales to an aspect-fill HBITMAP.
pub fn decode_bytes_to_thumbnail(
    bytes: &[u8],
    target_w: i32,
    target_h: i32,
    bg_argb: u32,
) -> Option<OwnedBitmap> {
    if bytes.is_empty() || target_w <= 0 || target_h <= 0 || bytes.len() > u32::MAX as usize {
        return None;
    }
    unsafe {
        let stream = sh_create_mem_stream(bytes);
        if stream.is_null() {
            return None;
        }
        let mut gp_bitmap: *mut GpBitmap = null_mut();
        let status = GdipCreateBitmapFromStream(stream as _, &mut gp_bitmap);
        let result = if status == 0 && !gp_bitmap.is_null() {
            let bmp = render_gp_image_cover(gp_bitmap as *mut GpImage, target_w, target_h, bg_argb);
            GdipDisposeImage(gp_bitmap as *mut GpImage);
            bmp
        } else {
            None
        };
        com_release(stream);
        result
    }
}

/// Decodes an image file from disk and immediately downscales to an aspect-fill HBITMAP.
pub fn decode_file_to_thumbnail(
    path: &Path,
    target_w: i32,
    target_h: i32,
    bg_argb: u32,
) -> Option<OwnedBitmap> {
    if !path.is_file() || target_w <= 0 || target_h <= 0 {
        return None;
    }
    let wide: Vec<u16> = path
        .to_string_lossy()
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    unsafe {
        let mut gp_bitmap: *mut GpBitmap = null_mut();
        let status = GdipCreateBitmapFromFile(wide.as_ptr(), &mut gp_bitmap);
        if status == 0 && !gp_bitmap.is_null() {
            let bmp = render_gp_image_cover(gp_bitmap as *mut GpImage, target_w, target_h, bg_argb);
            GdipDisposeImage(gp_bitmap as *mut GpImage);
            bmp
        } else {
            None
        }
    }
}

unsafe fn render_gp_image_cover(
    gp_image: *mut GpImage,
    target_w: i32,
    target_h: i32,
    bg_argb: u32,
) -> Option<OwnedBitmap> {
    let mut src_w: u32 = 0;
    let mut src_h: u32 = 0;
    if GdipGetImageWidth(gp_image, &mut src_w) != 0 || GdipGetImageHeight(gp_image, &mut src_h) != 0
    {
        return None;
    }
    if src_w == 0 || src_h == 0 {
        return None;
    }

    // Create a 32-bit DIB section of exact target dimensions
    let bmi = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: target_w,
            biHeight: -target_h, // top-down
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB,
            biSizeImage: 0,
            biXPelsPerMeter: 0,
            biYPelsPerMeter: 0,
            biClrUsed: 0,
            biClrImportant: 0,
        },
        bmiColors: [std::mem::zeroed(); 1],
    };

    let mem_dc: HDC = CreateCompatibleDC(null_mut());
    if mem_dc.is_null() {
        return None;
    }
    let mut bits: *mut c_void = null_mut();
    let hbitmap: HBITMAP = CreateDIBSection(mem_dc, &bmi, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
    if hbitmap.is_null() {
        DeleteDC(mem_dc);
        return None;
    }

    let old_obj = SelectObject(mem_dc, hbitmap as _);
    let mut graphics: *mut GpGraphics = null_mut();
    if GdipCreateFromHDC(mem_dc, &mut graphics) == 0 && !graphics.is_null() {
        GdipGraphicsClear(graphics, bg_argb);
        GdipSetInterpolationMode(graphics, InterpolationModeHighQualityBicubic);
        GdipSetPixelOffsetMode(graphics, PixelOffsetModeHalf);

        // Compute centered aspect-fill (cover) crop in source image coordinates
        let src_ratio = src_w as f64 / src_h as f64;
        let dst_ratio = target_w as f64 / target_h as f64;
        let (crop_x, crop_y, crop_w, crop_h) = if src_ratio > dst_ratio {
            let new_w = (src_h as f64 * dst_ratio).round() as i32;
            let x = ((src_w as i32 - new_w) / 2).max(0);
            (x, 0, new_w.max(1), src_h as i32)
        } else {
            let new_h = (src_w as f64 / dst_ratio).round() as i32;
            let y = ((src_h as i32 - new_h) / 2).max(0);
            (0, y, src_w as i32, new_h.max(1))
        };

        GdipDrawImageRectRectI(
            graphics,
            gp_image,
            0,
            0,
            target_w,
            target_h,
            crop_x,
            crop_y,
            crop_w,
            crop_h,
            UnitPixel,
            null(),
            0,
            null_mut(),
        );
        GdipDeleteGraphics(graphics);
    }

    SelectObject(mem_dc, old_obj);
    DeleteDC(mem_dc);

    Some(OwnedBitmap { hbitmap })
}

pub fn library_thumbnail(path:&Path,w:i32,h:i32,bg:u32)->Option<OwnedBitmap> {
    if let Some(image)=decode_file_to_thumbnail(path,w,h,bg){return Some(image);}
    use windows::{core::PCWSTR,Win32::{Foundation::SIZE,System::Com::*,UI::Shell::{IShellItemImageFactory,SHCreateItemFromParsingName,SIIGBF_THUMBNAILONLY}}};
    use std::os::windows::ffi::OsStrExt;
    let wide:Vec<_>=path.as_os_str().encode_wide().chain([0]).collect();
    unsafe {
        let init=CoInitializeEx(None,COINIT_APARTMENTTHREADED);
        let result=(||{
            let factory:IShellItemImageFactory=SHCreateItemFromParsingName(PCWSTR(wide.as_ptr()),None).ok()?;
            let raw=factory.GetImage(SIZE{cx:w,cy:w},SIIGBF_THUMBNAILONLY).ok()?;
            let bmp=OwnedBitmap{hbitmap:raw.0};
            let mut gp=null_mut();
            if windows_sys::Win32::Graphics::GdiPlus::GdipCreateBitmapFromHBITMAP(bmp.hbitmap,null_mut(),&mut gp)!=0 || gp.is_null(){return None;}
            let result=render_gp_image_cover(gp.cast(),w,h,bg);
            GdipDisposeImage(gp.cast());
            result
        })();
        if init.is_ok(){CoUninitialize();}
        result
    }
}
