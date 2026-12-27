use std::ptr::{null, null_mut};

use windows_sys::Win32::Foundation::{COLORREF, RECT};
use windows_sys::Win32::Graphics::Gdi::{
    CreateFontW, DrawTextW, SelectObject, SetBkMode, SetTextColor, CLEARTYPE_QUALITY,
    CLIP_DEFAULT_PRECIS, DEFAULT_CHARSET, DEFAULT_PITCH, FF_DONTCARE, FW_BOLD, FW_MEDIUM,
    FW_NORMAL, FW_SEMIBOLD, HBITMAP, HDC, HFONT, OUT_DEFAULT_PRECIS, TRANSPARENT,
};
use windows_sys::Win32::Graphics::GdiPlus::{
    CombineModeReplace, FillModeAlternate, GdipAddPathArc, GdipClosePathFigure,
    GdipCreateBitmapFromHBITMAP, GdipCreateFromHDC, GdipCreatePath, GdipCreatePen1,
    GdipCreateSolidFill, GdipDeleteBrush, GdipDeleteGraphics, GdipDeletePath, GdipDeletePen,
    GdipDisposeImage, GdipDrawImageRectI, GdipDrawLine, GdipDrawPath, GdipFillPath, GdipResetClip,
    GdipSetClipPath, GdipSetSmoothingMode, GpBrush, GpGraphics, GpImage, GpPath, GpPen,
    GpSolidFill, SmoothingModeAntiAlias, UnitPixel,
};

pub const fn rgb(r: u8, g: u8, b: u8) -> COLORREF {
    (r as u32) | ((g as u32) << 8) | ((b as u32) << 16)
}

pub const fn argb(a: u8, r: u8, g: u8, b: u8) -> u32 {
    ((a as u32) << 24) | ((r as u32) << 16) | ((g as u32) << 8) | (b as u32)
}

// Charcoal surfaces and muted green accents
pub const COL_BG: COLORREF = rgb(19, 20, 21);
pub const COL_SURFACE_ARGB: u32 = argb(255, 25, 26, 28);
pub const COL_SURFACE_ALT_ARGB: u32 = argb(255, 37, 39, 42);
pub const COL_SURFACE_HOVER_ARGB: u32 = argb(255, 50, 53, 57);
pub const COL_SURFACE_SELECTED_ARGB: u32 = argb(255, 41, 47, 50);
pub const COL_INPUT_BG: COLORREF = rgb(32, 34, 36);
pub const COL_INPUT_BG_ARGB: u32 = argb(255, 32, 34, 36);
pub const COL_BORDER_ARGB: u32 = argb(255, 55, 58, 61);
pub const COL_BORDER_SUBTLE_ARGB: u32 = argb(255, 41, 43, 45);
pub const COL_BORDER_FOCUS_ARGB: u32 = argb(255, 145, 181, 173);
pub const COL_THUMB_BG_ARGB: u32 = argb(255, 32, 34, 35);

pub const COL_TEXT_PRIMARY: COLORREF = rgb(244, 244, 243);
pub const COL_TEXT_SECONDARY: COLORREF = rgb(191, 194, 196);
pub const COL_TEXT_MUTED: COLORREF = rgb(153, 158, 161);
pub const COL_TEXT_WHITE: COLORREF = rgb(255, 255, 255);

pub const COL_ACCENT_ARGB: u32 = argb(255, 51, 105, 97);
pub const COL_ACCENT_HOVER_ARGB: u32 = argb(255, 65, 124, 113);
pub const COL_ACCENT_PRESSED_ARGB: u32 = argb(255, 40, 78, 72);
pub const COL_ACCENT_SOFT_ARGB: u32 = argb(255, 32, 54, 49);
pub const COL_ACCENT_TEXT: COLORREF = rgb(161, 217, 201);

pub const COL_SUCCESS: COLORREF = rgb(162, 225, 196);
pub const COL_SUCCESS_ARGB: u32 = argb(255, 116, 197, 168);
pub const COL_SUCCESS_BG_ARGB: u32 = argb(255, 33, 56, 50);

pub const COL_WARNING: COLORREF = rgb(251, 191, 36);
pub const COL_WARNING_ARGB: u32 = argb(255, 245, 158, 11);
pub const COL_WARNING_BG_ARGB: u32 = argb(255, 48, 36, 16);

pub const COL_DANGER: COLORREF = rgb(248, 113, 113);
pub const COL_DANGER_ARGB: u32 = argb(255, 220, 38, 38);
pub const COL_DANGER_HOVER_ARGB: u32 = argb(255, 185, 28, 28);
pub const COL_DANGER_BG_ARGB: u32 = argb(255, 48, 22, 25);

pub fn scale(px: i32, dpi: u32) -> i32 {
    ((px as i64 * dpi as i64) + 48) as i32 / 96
}

pub fn to_wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

pub fn create_font(px_height: i32, dpi: u32, weight: i32) -> HFONT {
    let face = to_wide("Segoe UI");
    let h = -scale(px_height, dpi);
    unsafe {
        CreateFontW(
            h,
            0,
            0,
            0,
            weight,
            0,
            0,
            0,
            DEFAULT_CHARSET as u32,
            OUT_DEFAULT_PRECIS as u32,
            CLIP_DEFAULT_PRECIS as u32,
            CLEARTYPE_QUALITY as u32,
            (DEFAULT_PITCH | FF_DONTCARE) as u32,
            face.as_ptr(),
        )
    }
}

pub struct FontSet {
    pub title: HFONT,
    pub heading: HFONT,
    pub body: HFONT,
    pub body_bold: HFONT,
    pub body_semi: HFONT,
    pub small: HFONT,
    pub small_semi: HFONT,
    pub micro: HFONT,
    pub mono: HFONT,
}

impl FontSet {
    pub fn new(dpi: u32) -> Self {
        let mono_face = to_wide("Consolas");
        let mono = unsafe {
            CreateFontW(
                -scale(12, dpi),
                0,
                0,
                0,
                FW_NORMAL as i32,
                0,
                0,
                0,
                DEFAULT_CHARSET as u32,
                OUT_DEFAULT_PRECIS as u32,
                CLIP_DEFAULT_PRECIS as u32,
                CLEARTYPE_QUALITY as u32,
                (DEFAULT_PITCH | FF_DONTCARE) as u32,
                mono_face.as_ptr(),
            )
        };
        Self {
            title: create_font(21, dpi, FW_SEMIBOLD as i32),
            heading: create_font(16, dpi, FW_SEMIBOLD as i32),
            body: create_font(14, dpi, FW_NORMAL as i32),
            body_bold: create_font(14, dpi, FW_BOLD as i32),
            body_semi: create_font(14, dpi, FW_SEMIBOLD as i32),
            small: create_font(13, dpi, FW_NORMAL as i32),
            small_semi: create_font(13, dpi, FW_SEMIBOLD as i32),
            micro: create_font(12, dpi, FW_MEDIUM as i32),
            mono,
        }
    }

    pub fn dispose(&mut self) {
        use windows_sys::Win32::Graphics::Gdi::DeleteObject;
        for f in [
            &mut self.title,
            &mut self.heading,
            &mut self.body,
            &mut self.body_bold,
            &mut self.body_semi,
            &mut self.small,
            &mut self.small_semi,
            &mut self.micro,
            &mut self.mono,
        ] {
            if !f.is_null() {
                unsafe { DeleteObject(*f as _) };
                *f = null_mut();
            }
        }
    }
}

impl Drop for FontSet {
    fn drop(&mut self) {
        self.dispose();
    }
}

/// Wrapper around a GDI+ Graphics handle bound to an HDC for anti-aliased rounded primitives.
pub struct GpCanvas {
    gfx: *mut GpGraphics,
}

pub enum SidebarIcon { Explore, Books, Exit, Steam }

impl GpCanvas {
    pub fn from_hdc(hdc: HDC) -> Option<Self> {
        let mut gfx: *mut GpGraphics = null_mut();
        let status = unsafe { GdipCreateFromHDC(hdc, &mut gfx) };
        if status == 0 && !gfx.is_null() {
            unsafe {
                GdipSetSmoothingMode(gfx, SmoothingModeAntiAlias);
            }
            Some(Self { gfx })
        } else {
            None
        }
    }

    pub fn fill_round_rect(&self, rect: RECT, radius: f32, fill_argb: u32) {
        self.draw_round_rect(rect, radius, Some(fill_argb), None, 0.0);
    }

    pub fn stroke_round_rect(&self, rect: RECT, radius: f32, stroke_argb: u32, width: f32) {
        self.draw_round_rect(rect, radius, None, Some(stroke_argb), width);
    }

    pub fn fill_stroke_round_rect(
        &self,
        rect: RECT,
        radius: f32,
        fill_argb: u32,
        stroke_argb: u32,
        width: f32,
    ) {
        self.draw_round_rect(rect, radius, Some(fill_argb), Some(stroke_argb), width);
    }

    pub fn draw_round_rect(
        &self,
        rect: RECT,
        radius: f32,
        fill_argb: Option<u32>,
        stroke_argb: Option<u32>,
        stroke_width: f32,
    ) {
        let x = rect.left as f32;
        let y = rect.top as f32;
        let w = (rect.right - rect.left) as f32;
        let h = (rect.bottom - rect.top) as f32;
        if w <= 1.0 || h <= 1.0 {
            return;
        }
        unsafe {
            let path = create_round_path(x, y, w, h, radius);
            if path.is_null() {
                return;
            }
            if let Some(col) = fill_argb {
                let mut brush: *mut GpSolidFill = null_mut();
                if GdipCreateSolidFill(col, &mut brush) == 0 && !brush.is_null() {
                    GdipFillPath(self.gfx, brush as *mut GpBrush, path);
                    GdipDeleteBrush(brush as *mut GpBrush);
                }
            }
            if let Some(col) = stroke_argb {
                let mut pen: *mut GpPen = null_mut();
                if GdipCreatePen1(col, stroke_width, UnitPixel, &mut pen) == 0 && !pen.is_null() {
                    GdipDrawPath(self.gfx, pen, path);
                    GdipDeletePen(pen);
                }
            }
            GdipDeletePath(path);
        }
    }

    pub fn draw_bitmap_rounded(&self, hbmp: HBITMAP, rect: RECT, radius: f32) {
        if hbmp.is_null() {
            return;
        }
        let x = rect.left as f32;
        let y = rect.top as f32;
        let w = (rect.right - rect.left) as f32;
        let h = (rect.bottom - rect.top) as f32;
        if w <= 1.0 || h <= 1.0 {
            return;
        }
        unsafe {
            let mut gp_bmp: *mut windows_sys::Win32::Graphics::GdiPlus::GpBitmap = null_mut();
            if GdipCreateBitmapFromHBITMAP(hbmp, null_mut(), &mut gp_bmp) != 0 || gp_bmp.is_null() {
                return;
            }
            let path = create_round_path(x, y, w, h, radius);
            if !path.is_null() {
                GdipSetClipPath(self.gfx, path, CombineModeReplace);
                GdipDrawImageRectI(
                    self.gfx,
                    gp_bmp as *mut GpImage,
                    rect.left,
                    rect.top,
                    rect.right - rect.left,
                    rect.bottom - rect.top,
                );
                GdipResetClip(self.gfx);
                GdipDeletePath(path);
            }
            GdipDisposeImage(gp_bmp as *mut GpImage);
        }
    }

    pub fn fill_circle(&self, cx: f32, cy: f32, r: f32, fill_argb: u32) {
        use windows_sys::Win32::Graphics::GdiPlus::GdipFillEllipse;
        unsafe {
            let mut brush: *mut GpSolidFill = null_mut();
            if GdipCreateSolidFill(fill_argb, &mut brush) == 0 && !brush.is_null() {
                GdipFillEllipse(
                    self.gfx,
                    brush as *mut GpBrush,
                    cx - r,
                    cy - r,
                    r * 2.0,
                    r * 2.0,
                );
                GdipDeleteBrush(brush as *mut GpBrush);
            }
        }
    }

    pub fn sidebar_icon(&self, rect: RECT, icon: SidebarIcon, color:u32, dpi:u32) {
        let k=dpi as f32/96.;
        let x=rect.left as f32+22.*k;
        let y=(rect.top+rect.bottom) as f32/2.;
        let at=|dx:f32,dy:f32|(x+dx*k,y+dy*k);
        unsafe {
            let mut pen=null_mut();
            if GdipCreatePen1(color,1.65*k,UnitPixel,&mut pen)!=0{return;}
            let line=|a,b,c,d|{let (x1,y1)=at(a,b);let (x2,y2)=at(c,d);GdipDrawLine(self.gfx,pen,x1,y1,x2,y2);};
            let ring=|a:f32,b:f32,r:f32|{
                let (left,top)=at(a-r,b-r);
                windows_sys::Win32::Graphics::GdiPlus::GdipDrawEllipse(self.gfx,pen,left,top,r*2.*k,r*2.*k);
            };
            match icon {
                SidebarIcon::Explore=>{
                    ring(0.,0.,8.5);
                    line(-4.,4.,-1.4,-1.4);line(-1.4,-1.4,4.,-4.);
                    line(4.,-4.,1.4,1.4);line(1.4,1.4,-4.,4.);
                }
                SidebarIcon::Books=>{
                    for a in [-7.,-3.] {line(a,-7.,a,8.);}
                    line(1.,-6.,5.,-7.);line(5.,-7.,9.,7.);line(9.,7.,5.,8.);line(5.,8.,1.,-6.);
                }
                SidebarIcon::Exit=>{
                    line(0.,-7.,-7.,-7.);line(-7.,-7.,-7.,7.);line(-7.,7.,0.,7.);
                    line(-2.,0.,9.,0.);line(5.,-4.,9.,0.);line(5.,4.,9.,0.);
                }
                SidebarIcon::Steam=>{
                    self.fill_circle(x,y,12.*k,argb(255,30,88,134));
                    ring(4.,-4.,4.);ring(-3.,4.,2.7);
                    line(-11.,0.,-3.,4.);line(-4.,1.,0.,-5.);line(-1.,5.,6.,-1.);
                    self.fill_circle(x+4.*k,y-4.*k,1.7*k,color);
                }
            }
            GdipDeletePen(pen);
        }
    }

    pub fn draw_checkmark(&self, rect: RECT, stroke_argb: u32, width: f32) {
        let x = rect.left as f32;
        let y = rect.top as f32;
        let w = (rect.right - rect.left) as f32;
        let h = (rect.bottom - rect.top) as f32;
        if w <= 2.0 || h <= 2.0 {
            return;
        }
        let x0 = x + w * 0.24;
        let y0 = y + h * 0.52;
        let x1 = x + w * 0.43;
        let y1 = y + h * 0.72;
        let x2 = x + w * 0.77;
        let y2 = y + h * 0.30;
        unsafe {
            let mut pen: *mut GpPen = null_mut();
            if GdipCreatePen1(stroke_argb, width, UnitPixel, &mut pen) == 0 && !pen.is_null() {
                GdipDrawLine(self.gfx, pen, x0, y0, x1, y1);
                GdipDrawLine(self.gfx, pen, x1, y1, x2, y2);
                GdipDeletePen(pen);
            }
        }
    }
}

impl Drop for GpCanvas {
    fn drop(&mut self) {
        if !self.gfx.is_null() {
            unsafe {
                GdipDeleteGraphics(self.gfx);
            }
        }
    }
}

unsafe fn create_round_path(x: f32, y: f32, w: f32, h: f32, radius: f32) -> *mut GpPath {
    let mut path: *mut GpPath = null_mut();
    if GdipCreatePath(FillModeAlternate, &mut path) != 0 || path.is_null() {
        return null_mut();
    }
    let r = radius.min(w * 0.5).min(h * 0.5).max(0.5);
    let d = r * 2.0;
    GdipAddPathArc(path, x, y, d, d, 180.0, 90.0);
    GdipAddPathArc(path, x + w - d, y, d, d, 270.0, 90.0);
    GdipAddPathArc(path, x + w - d, y + h - d, d, d, 0.0, 90.0);
    GdipAddPathArc(path, x, y + h - d, d, d, 90.0, 90.0);
    GdipClosePathFigure(path);
    path
}

pub fn draw_text(hdc: HDC, font: HFONT, text: &str, mut rect: RECT, color: COLORREF, flags: u32) {
    let wide: Vec<u16> = text.encode_utf16().collect();
    if wide.is_empty() {
        return;
    }
    unsafe {
        let old = SelectObject(hdc, font as _);
        SetBkMode(hdc, TRANSPARENT as i32);
        SetTextColor(hdc, color);
        DrawTextW(hdc, wide.as_ptr(), wide.len() as i32, &mut rect, flags);
        SelectObject(hdc, old);
    }
}

pub fn measure_text_width(hdc: HDC, font: HFONT, text: &str) -> i32 {
    use windows_sys::Win32::Foundation::SIZE;
    use windows_sys::Win32::Graphics::Gdi::GetTextExtentPoint32W;
    let wide: Vec<u16> = text.encode_utf16().collect();
    if wide.is_empty() {
        return 0;
    }
    unsafe {
        let old = SelectObject(hdc, font as _);
        let mut sz = SIZE { cx: 0, cy: 0 };
        GetTextExtentPoint32W(hdc, wide.as_ptr(), wide.len() as i32, &mut sz);
        SelectObject(hdc, old);
        sz.cx
    }
}

pub fn point_in_rect(x: i32, y: i32, r: RECT) -> bool {
    x >= r.left && x < r.right && y >= r.top && y < r.bottom
}

pub fn draw_placeholder_thumb(
    hdc: HDC,
    canvas: &GpCanvas,
    rect: RECT,
    dpi: u32,
    label: &str,
    font: HFONT,
) {
    canvas.fill_stroke_round_rect(
        rect,
        scale(8, dpi) as f32,
        COL_THUMB_BG_ARGB,
        COL_BORDER_SUBTLE_ARGB,
        1.0,
    );
    let _ = null::<u8>();
    use windows_sys::Win32::Graphics::Gdi::{DT_CENTER, DT_SINGLELINE, DT_VCENTER};
    draw_text(
        hdc,
        font,
        label,
        rect,
        COL_TEXT_MUTED,
        DT_CENTER | DT_VCENTER | DT_SINGLELINE,
    );
}
