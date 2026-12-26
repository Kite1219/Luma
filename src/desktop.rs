use super::*;
// Windows 11's raised desktop composites layered children in this order:
// Explorer's DefView (icons), Luma, Explorer's WorkerW (static wallpaper).
pub unsafe fn attach() -> HWND {
    let p = FindWindowW(w!("Progman"), null());
    if p.is_null() || GetWindowLongW(p, GWL_EXSTYLE) as u32 & WS_EX_NOREDIRECTIONBITMAP == 0 {
        return null_mut();
    }
    SendMessageTimeoutW(p, 0x052c, 0xd, 1, SMTO_ABORTIFHUNG, 1200, null_mut());
    let view = FindWindowExW(p, null_mut(), w!("SHELLDLL_DefView"), null());
    if view.is_null() {
        return null_mut();
    }
    let h = CreateWindowExW(
        WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE,
        w!("LumaCanvas"),
        w!("Luma"),
        WS_CHILD,
        0,
        0,
        1,
        1,
        p,
        null_mut(),
        GetModuleHandleW(null()),
        null(),
    );
    if !h.is_null() && (SetLayeredWindowAttributes(h, 0, 255, LWA_ALPHA) == 0 || !position(h)) {
        DestroyWindow(h);
        return null_mut();
    }
    h
}
pub unsafe fn position(h: HWND) -> bool {
    let p = GetParent(h);
    let view = FindWindowExW(p, null_mut(), w!("SHELLDLL_DefView"), null());
    let mut pt = POINT::default();
    ScreenToClient(p, &mut pt);
    !view.is_null()
        && SetWindowPos(
            h,
            view,
            pt.x,
            pt.y,
            GetSystemMetrics(SM_CXSCREEN),
            GetSystemMetrics(SM_CYSCREEN),
            SWP_NOACTIVATE | SWP_SHOWWINDOW,
        ) != 0
}
// Remember a game behind a smaller foreground overlay until it actually
// minimizes, changes size, or leaves the active virtual desktop.
pub unsafe fn covered() -> bool {
    thread_local! {static LAST:std::cell::Cell<HWND>=const{std::cell::Cell::new(null_mut())};}
    let front = GetForegroundWindow();
    LAST.with(|last| {
        if fills_work_area(front) {
            last.set(front);
            true
        } else if last.get() != front && fills_work_area(last.get()) {
            true
        } else {
            last.set(null_mut());
            false
        }
    })
}
unsafe fn fills_work_area(h: HWND) -> bool {
    use windows_sys::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED};

    if h.is_null() || h == GetShellWindow() || IsWindowVisible(h) == 0 || IsIconic(h) != 0 {
        return false;
    }
    let mut r = RECT::default();
    let mut work = RECT::default();
    if GetWindowRect(h, &mut r) == 0
        || SystemParametersInfoW(SPI_GETWORKAREA, 0, (&mut work as *mut RECT).cast(), 0) == 0
    {
        return false;
    }
    let mut cloaked = 0u32;
    DwmGetWindowAttribute(
        h,
        DWMWA_CLOAKED as u32,
        (&mut cloaked as *mut u32).cast(),
        4,
    );
    cloaked == 0
        && r.left <= work.left
        && r.top <= work.top
        && r.right >= work.right
        && r.bottom >= work.bottom
}
pub unsafe extern "system" fn paint(h: HWND, m: u32, a: usize, b: isize) -> isize {
    match m {
        WM_ERASEBKGND => 1,
        WM_NCHITTEST => HTTRANSPARENT as isize,
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            let dc = BeginPaint(h, &mut ps);
            let mut rect = RECT::default();
            GetClientRect(h, &mut rect);
            PLAYER.with(|state| {
                let mut state = state.borrow_mut();
                if let Some(s) = state.as_mut() {
                    if s.hidden || rect.bottom <= 0 || rect.right <= 0 {
                        return;
                    }
                    let width = s.clip.width as i32;
                    let height = s.clip.height as i32;
                    let count = s.clip.count as i32;
                    let (x, y, dw, dh) = cover(width, height * count, rect.right, rect.bottom);
                    let result = s.clip.draw(|i, pixels| {
                        let top = y + dh * i as i32 / count;
                        let bottom = y + dh * (i as i32 + 1) / count;
                        let info = BITMAPINFO {
                            bmiHeader: BITMAPINFOHEADER {
                                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                                biWidth: width,
                                biHeight: -(height),
                                biPlanes: 1,
                                biBitCount: 24,
                                biCompression: BI_RGB,
                                ..Default::default()
                            },
                            ..Default::default()
                        };
                        StretchDIBits(
                            dc,
                            x,
                            top,
                            dw,
                            bottom - top,
                            0,
                            0,
                            width,
                            height,
                            pixels.as_ptr().cast(),
                            &info,
                            DIB_RGB_COLORS,
                            SRCCOPY,
                        );
                    });
                    if result.is_err() && !s.paused {
                        s.paused = true;
                        PostMessageW(s.tray, DECODE_FAILED, 0, 0);
                    }
                }
            });
            EndPaint(h, &ps);
            0
        }
        _ => DefWindowProcW(h, m, a, b),
    }
}

// Center-crop after a display change, without distorting a saved loop.
fn cover(w: i32, h: i32, screen_w: i32, screen_h: i32) -> (i32, i32, i32, i32) {
    let scale = (screen_w as f64 / w as f64).max(screen_h as f64 / h as f64);
    let dw = (scale * w as f64).round() as i32;
    let dh = (scale * h as f64).round() as i32;
    ((screen_w - dw) / 2, (screen_h - dh) / 2, dw, dh)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn no_stretch() {
        assert_eq!(cover(1920, 1080, 1920, 1200), (-106, 0, 2133, 1200));
        assert_eq!(cover(1920, 1200, 1920, 1080), (0, -60, 1920, 1200));
    }
}
