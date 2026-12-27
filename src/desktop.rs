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
    let (cw, ch) = (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN));
    let mut pt = POINT::default();
    ScreenToClient(p, &mut pt);
    !view.is_null()
        && cw > 0
        && ch > 0
        && SetWindowPos(
            h,
            view,
            pt.x,
            pt.y,
            cw,
            ch,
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
                    if s.hidden || rect.bottom <= rect.top || rect.right <= rect.left {
                        return;
                    }
                    let width = s.clip.width as i32;
                    let height = s.clip.height as i32;
                    let count = s.clip.count as i32;
                    let (x, y, dw, dh) = placement(
                        width,
                        height * count,
                        rect.right - rect.left,
                        rect.bottom - rect.top,
                        s.fit,
                    );
                    if x > 0 || y > 0 || x + dw < rect.right || y + dh < rect.bottom {
                        let black = GetStockObject(BLACK_BRUSH) as HBRUSH;
                        for bar in bar_rects(x, y, dw, dh, rect) {
                            if bar.right > bar.left && bar.bottom > bar.top {
                                FillRect(dc, &bar, black);
                            }
                        }
                    }
                    let result = s.clip.draw(|i, pixels| {
                        let top = y + (dh as i64 * i as i64 / count as i64) as i32;
                        let bottom = y + (dh as i64 * (i as i64 + 1) / count as i64) as i32;
                        if bottom <= rect.top || top >= rect.bottom || bottom <= top {
                            return;
                        }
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

fn bar_rects(x: i32, y: i32, dw: i32, dh: i32, rect: RECT) -> [RECT; 4] {
    [
        RECT {
            left: rect.left,
            top: rect.top,
            right: rect.left + x,
            bottom: rect.bottom,
        },
        RECT {
            left: rect.left + x + dw,
            top: rect.top,
            right: rect.right,
            bottom: rect.bottom,
        },
        RECT {
            left: rect.left,
            top: rect.top,
            right: rect.right,
            bottom: rect.top + y,
        },
        RECT {
            left: rect.left,
            top: rect.top + y + dh,
            right: rect.right,
            bottom: rect.bottom,
        },
    ]
}

// Center-crop or letterbox after a display change, without distorting a saved loop.
fn placement(w: i32, h: i32, screen_w: i32, screen_h: i32, fit: bool) -> (i32, i32, i32, i32) {
    if w <= 0 || h <= 0 || screen_w <= 0 || screen_h <= 0 {
        return (0, 0, screen_w.max(0), screen_h.max(0));
    }
    let (sx, sy) = (screen_w as f64 / w as f64, screen_h as f64 / h as f64);
    let scale = if fit { sx.min(sy) } else { sx.max(sy) };
    let mut dw = (scale * w as f64).round() as i32;
    let mut dh = (scale * h as f64).round() as i32;
    if fit {
        dw = dw.clamp(1, screen_w);
        dh = dh.clamp(1, screen_h);
    } else {
        dw = dw.max(screen_w);
        dh = dh.max(screen_h);
    }
    ((screen_w - dw) / 2, (screen_h - dh) / 2, dw, dh)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn no_stretch() {
        let sources = [
            (1920, 1080),
            (1920, 1200),
            (1080, 1920),
            (2560, 3200),
            (3440, 1440),
        ];
        let screens = [
            (1080, 1920),
            (2560, 3200),
            (3440, 1440),
            (1920, 1200),
            (3840, 2160),
            (1280, 1024),
            (1366, 768),
        ];
        for (sw, sh) in sources {
            for (w, h) in screens {
                for fit in [true, false] {
                    let (x, y, a, b) = placement(sw, sh, w, h, fit);
                    // Within 1 pixel rounding of the true aspect ratio.
                    let err = (a as i64 * sh as i64 - b as i64 * sw as i64).abs();
                    assert!(
                        err <= sw.max(sh) as i64,
                        "src={sw}x{sh} dst={w}x{h} fit={fit} got=({x},{y},{a},{b}) err={err}"
                    );
                    if fit {
                        assert!(x >= 0 && y >= 0 && x + a <= w && y + b <= h);
                    } else {
                        assert!(x <= 0 && y <= 0 && x + a >= w && y + b >= h);
                    }
                }
            }
        }
        assert_eq!(
            placement(1920, 1080, 1920, 1200, false),
            (-106, 0, 2133, 1200)
        );
        assert_eq!(
            placement(1920, 1200, 1920, 1080, false),
            (0, -60, 1920, 1200)
        );
        assert_eq!(placement(2560, 3200, 1920, 1080, true), (528, 0, 864, 1080));
        assert_eq!(placement(0, 1080, 1920, 1080, true), (0, 0, 1920, 1080));
    }

    #[test]
    fn bar_rects_clear_single_pixel_right_gap() {
        let rect = RECT {
            left: 0,
            top: 0,
            right: 1366,
            bottom: 768,
        };
        let (x, y, dw, dh) = placement(1920, 1080, 1366, 768, true);
        assert_eq!((x, y, dw, dh), (0, 0, 1365, 768));
        assert!(x + dw < rect.right);
        let bars = bar_rects(x, y, dw, dh, rect);
        assert_eq!(
            (bars[1].left, bars[1].right, bars[1].top, bars[1].bottom),
            (1365, 1366, 0, 768)
        );
    }
}
