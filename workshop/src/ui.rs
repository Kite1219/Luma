use std::collections::{HashMap, HashSet};
use std::ffi::c_void;
use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use windows_sys::Win32::Foundation::{
    COLORREF, HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM,
};
use windows_sys::Win32::Graphics::Dwm::{DwmSetWindowAttribute, DWMWA_USE_IMMERSIVE_DARK_MODE};
use windows_sys::Win32::Graphics::Gdi::{
    BeginPaint, BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, CreateSolidBrush, DeleteDC,
    DeleteObject, EndPaint, FillRect, GetMonitorInfoW, InvalidateRect, MonitorFromPoint,
    MonitorFromRect, MonitorFromWindow, SelectObject, SetBkColor, SetTextColor, UpdateWindow,
    DT_CALCRECT, DT_CENTER, DT_END_ELLIPSIS, DT_LEFT, DT_NOPREFIX, DT_SINGLELINE, DT_VCENTER,
    DT_WORDBREAK, HBRUSH, HDC, MONITORINFO, MONITOR_DEFAULTTONEAREST, MONITOR_DEFAULTTOPRIMARY,
    PAINTSTRUCT, SRCCOPY,
};
use windows_sys::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, GetClipboardData, OpenClipboard, SetClipboardData,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE};
use windows_sys::Win32::UI::HiDpi::GetDpiForWindow;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    EnableWindow, GetKeyState, ReleaseCapture, SetCapture, SetFocus, TrackMouseEvent, TME_LEAVE,
    TRACKMOUSEEVENT, VK_CONTROL, VK_DELETE, VK_ESCAPE, VK_SHIFT,
};
use windows_sys::Win32::UI::Shell::ShellExecuteW;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetClientRect, GetMessageW,
    GetWindowLongPtrW, GetWindowPlacement, GetWindowRect, GetWindowTextLengthW, GetWindowTextW,
    IsIconic, IsZoomed, LoadCursorW, LoadIconW, MessageBoxW, MoveWindow, PostMessageW,
    PostQuitMessage, RegisterClassW, SendMessageW, SetWindowLongPtrW, SetWindowTextW, ShowWindow,
    TranslateMessage, CREATESTRUCTW, EN_CHANGE, ES_AUTOHSCROLL, ES_AUTOVSCROLL, ES_MULTILINE,
    ES_READONLY, GWLP_USERDATA, IDC_ARROW, IDC_HAND, MB_ICONWARNING, MB_YESNO, MSG, SW_HIDE,
    SW_SHOW, SW_SHOWMAXIMIZED, SW_SHOWNORMAL, WINDOWPLACEMENT, WM_APP, WM_CANCELMODE,
    WM_CAPTURECHANGED, WM_CLOSE, WM_COMMAND, WM_CREATE, WM_CTLCOLOREDIT, WM_CTLCOLORSTATIC,
    WM_DESTROY, WM_DPICHANGED, WM_ERASEBKGND, WM_GETMINMAXINFO, WM_LBUTTONDOWN, WM_LBUTTONUP,
    WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_PAINT, WM_SIZE, WNDCLASSW, WPF_RESTORETOMAXIMIZED, WS_CAPTION,
    WS_CHILD, WS_CLIPCHILDREN, WS_EX_DLGMODALFRAME, WS_OVERLAPPEDWINDOW, WS_SYSMENU, WS_TABSTOP,
    WS_VISIBLE, WS_VSCROLL,
};

use crate::browse_ui::{
    BrowseAction, BrowseDoneMsg, BrowseHit, BrowseState, BrowseThumbMsg, WM_APP_BROWSE_DONE,
    WM_APP_BROWSE_THUMB,
};
use crate::config::{
    centered_window_rect, clamp_window_rect, AppConfig, DEFAULT_WINDOW_HEIGHT, DEFAULT_WINDOW_WIDTH,
};
use crate::image_util::{
    decode_bytes_to_thumbnail, library_thumbnail, OwnedBitmap, ThumbnailCache,
};
use crate::library::{find_existing_item_folder, scan_directory, LibSelection, WallpaperEntry};
use crate::parser::{format_bytes, parse_workshop_input};
use crate::steam_api::{download_bytes, fetch_workshop_details, WorkshopMetadata};
use crate::steamcmd::{
    default_install_dir, detect_cached_steam_account, detect_steamcmd, download_workshop_item,
    import_existing_folder, install_steamcmd, workshop_content_dir, DownloadError, DownloadOutcome,
    DownloadRequest,
};
use crate::theme::{
    draw_placeholder_thumb, draw_text, measure_text_width, point_in_rect, scale, to_wide, FontSet,
    GpCanvas, COL_ACCENT_ARGB, COL_ACCENT_HOVER_ARGB, COL_ACCENT_PRESSED_ARGB,
    COL_ACCENT_SOFT_ARGB, COL_ACCENT_TEXT, COL_BG, COL_BORDER_ARGB, COL_BORDER_FOCUS_ARGB,
    COL_BORDER_SUBTLE_ARGB, COL_DANGER, COL_DANGER_ARGB, COL_DANGER_BG_ARGB, COL_DANGER_HOVER_ARGB,
    COL_INPUT_BG, COL_INPUT_BG_ARGB, COL_SUCCESS, COL_SUCCESS_ARGB, COL_SUCCESS_BG_ARGB,
    COL_SURFACE_ALT_ARGB, COL_SURFACE_ARGB, COL_SURFACE_HOVER_ARGB, COL_SURFACE_SELECTED_ARGB,
    COL_TEXT_MUTED, COL_TEXT_PRIMARY, COL_TEXT_SECONDARY, COL_TEXT_WHITE, COL_THUMB_BG_ARGB,
    COL_WARNING, COL_WARNING_ARGB, COL_WARNING_BG_ARGB,
};

// Custom window messages sent from background threads to UI thread
const WM_APP_META_DONE: u32 = WM_APP + 1;
const WM_APP_META_THUMB: u32 = WM_APP + 2;
const WM_APP_PROGRESS: u32 = WM_APP + 3;
const WM_APP_LOG: u32 = WM_APP + 4;
const WM_APP_DOWNLOAD_DONE: u32 = WM_APP + 5;
const WM_APP_STEAMCMD_INSTALLED: u32 = WM_APP + 6;
const WM_APP_LIB_THUMB: u32 = WM_APP + 7;
const WM_APP_IMPORT_DONE: u32 = WM_APP + 8;

// Child control IDs
const IDC_URL_EDIT: usize = 101;
const IDC_LOG_EDIT: usize = 103;
const IDC_SEARCH_EDIT: usize = 104;
const IDC_PAGE: usize = 105;

// Windows edit & mouse messages
const EM_SETSEL: u32 = 0x00B1;
const WM_MOUSELEAVE: u32 = 0x02A3;
const CF_UNICODETEXT: u32 = 13;
const TIMER_PROGRESS_ANIM: usize = 1;

// Settings dialog control IDs
const WM_SIGNED_IN: u32 = WM_APP + 80;
const IDS_USER_EDIT: usize = 209;
const IDS_SIGN_IN: usize = 210;
const IDS_CANCEL: usize = 212;

#[derive(Clone, Copy, PartialEq, Eq)]
enum ActiveTab {
    Downloader,
    Workshop,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum StatusTone {
    Neutral,
    Info,
    Success,
    Warning,
    Error,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum HitId {
    None,
    TabDownloader,
    TabWorkshop,
    AccountBtn,
    SettingsBtn,
    PasteBtn,
    FetchBtn,
    OpenOutBtn,
    DownloadBtn,
    ToggleLogBtn,
    PreviewFolderBtn,
    PreviewMedia,
    PreviewOpenBtn,
    PreviewCopyIdBtn,
    RefreshLibBtn,
    LibSelectAllBtn,
    LibClearSelBtn,
    LibBulkDeleteBtn,
    LogCopyBtn,
    LogClearBtn,
    LibRow(usize),
    LibRowCheck(usize),
    LibRowFolder(usize),
    LibRowAction(usize), // Open for saved, Import for cache
    LibRowDelete(usize),
}

#[derive(Clone)]
enum PreviewSource {
    None,
    Remote(WorkshopMetadata),
    Local(WallpaperEntry),
}

struct MetaDoneMsg {
    request_id: u64,
    result: Result<WorkshopMetadata, String>,
}

struct MetaThumbMsg {
    request_id: u64,
    bitmap: Option<OwnedBitmap>,
}

struct ProgressMsg {
    done: u64,
    total: u64,
    text: String,
}

struct DownloadDoneMsg {
    result: Result<DownloadOutcome, DownloadError>,
}

struct SteamCmdInstalledMsg {
    result: Result<PathBuf, String>,
}

struct LibThumbMsg {
    key: String,
    bitmap: Option<OwnedBitmap>,
}

struct ImportDoneMsg {
    item_id: String,
    result: Result<PathBuf, String>,
}

struct Layout {
    client_w: i32,
    client_h: i32,
    header_rect: RECT,
    tab_group: RECT,
    tab_downloader: RECT,
    tab_workshop: RECT,
    account_btn: RECT,
    settings_btn: RECT,
    input_card: RECT,
    url_box: RECT,
    paste_btn: RECT,
    fetch_btn: RECT,
    open_out_btn: RECT,
    download_btn: RECT,
    progress_bar: RECT,
    toggle_log_btn: RECT,
    preview_card: RECT,
    preview_thumb: RECT,
    preview_folder_btn: RECT,
    preview_open_btn: RECT,
    preview_copy_id_btn: RECT,
    lib_card: RECT,
    lib_header: RECT,
    lib_refresh_btn: RECT,
    lib_viewport: RECT,
    lib_row_h: i32,
    lib_row_gap: i32,
    scrollbar_track: RECT,
    log_panel: RECT,
    log_copy_btn: RECT,
    log_clear_btn: RECT,
}

impl Default for Layout {
    fn default() -> Self {
        unsafe { std::mem::zeroed() }
    }
}

struct AppState {
    pending: Option<(String, String, String, u64)>,
    applying: bool,
    applying_kind: Option<String>,
    hwnd: HWND,
    dpi: u32,
    fonts: FontSet,
    bg_brush: HBRUSH,
    input_brush: HBRUSH,
    surface_brush: HBRUSH,

    url_edit: HWND,
    log_edit: HWND,
    suppress_url_change: bool,

    config: AppConfig,
    steamcmd_path: Option<PathBuf>,
    cached_account: Option<String>,
    avatar: Option<OwnedBitmap>,

    // Fetching / download state
    meta_seq: u64,
    last_parsed_id: String,
    fetching_meta: bool,
    busy_download: bool,
    busy_install: bool,
    active_download_id: Option<String>,
    cancel_flag: Arc<AtomicBool>,
    progress_fraction: f32,
    progress_indeterminate: bool,
    progress_phase: f32,
    status_text: String,
    status_tone: StatusTone,

    // Preview & library
    preview: PreviewSource,
    preview_thumb: Option<OwnedBitmap>,
    library: Vec<WallpaperEntry>,
    selected_lib_idx: Option<usize>,
    lib_selection: LibSelection,
    thumb_cache: ThumbnailCache,
    inflight_thumbs: HashSet<String>,
    failed_art: HashSet<String>,
    scroll_y: i32,

    // UI interaction
    active_tab: ActiveTab,
    browse: BrowseState,
    layout: Layout,
    log_open: bool,
    logs: Vec<String>,
    hovered: HitId,
    pressed: HitId,
    drag_grab: Option<i32>,
    tracking_mouse: bool,
    settings_hwnd: HWND,
}

fn try_set_window_theme(hwnd: HWND, sub_app_name: &str) {
    use windows_sys::Win32::System::LibraryLoader::{
        GetModuleHandleA, GetProcAddress, LoadLibraryA,
    };
    type SetWindowThemeFn = unsafe extern "system" fn(HWND, *const u16, *const u16) -> i32;
    unsafe {
        let mut hmod = GetModuleHandleA(b"uxtheme.dll\0".as_ptr());
        if hmod.is_null() {
            hmod = LoadLibraryA(b"uxtheme.dll\0".as_ptr());
        }
        if hmod.is_null() {
            return;
        }
        let Some(proc_fn) = GetProcAddress(hmod, b"SetWindowTheme\0".as_ptr()) else {
            return;
        };
        let func: SetWindowThemeFn = std::mem::transmute(proc_fn);
        let sub = to_wide(sub_app_name);
        let _ = func(hwnd, sub.as_ptr(), null());
    }
}

fn post_boxed<T>(hwnd: HWND, msg: u32, value: T) {
    let ptr = Box::into_raw(Box::new(value));
    let ok = unsafe { PostMessageW(hwnd, msg, 0, ptr as LPARAM) };
    if ok == 0 {
        unsafe { drop(Box::from_raw(ptr)) };
    }
}

pub fn run(hinstance: HINSTANCE) -> i32 {
    let class_name = to_wide("LumaWorkshopMain");
    unsafe {
        use windows_sys::Win32::{
            Foundation::{GetLastError, ERROR_ALREADY_EXISTS},
            System::Threading::CreateMutexW,
            UI::WindowsAndMessaging::{FindWindowW, SetForegroundWindow, SW_RESTORE},
        };
        let guard = CreateMutexW(null(), 0, to_wide("Local\\Luma.Workshop").as_ptr());
        if guard.is_null() {
            return 1;
        }
        if GetLastError() == ERROR_ALREADY_EXISTS {
            let prior = FindWindowW(class_name.as_ptr(), null());
            if !prior.is_null() {
                if IsIconic(prior) != 0 {
                    ShowWindow(prior, SW_RESTORE);
                }
                SetForegroundWindow(prior);
            }
            return 0;
        }
    }
    let icon = unsafe { LoadIconW(hinstance, 1usize as *const u16) };
    let cursor = unsafe { LoadCursorW(null_mut(), IDC_ARROW) };

    let wc = WNDCLASSW {
        style: 0,
        lpfnWndProc: Some(main_wnd_proc),
        cbClsExtra: 0,
        cbWndExtra: 0,
        hInstance: hinstance,
        hIcon: icon,
        hCursor: cursor,
        hbrBackground: null_mut(),
        lpszMenuName: null(),
        lpszClassName: class_name.as_ptr(),
    };
    unsafe {
        RegisterClassW(&wc);
    }

    // Register settings dialog class once
    let settings_class = to_wide("LumaWorkshopSettings");
    let swc = WNDCLASSW {
        style: 0,
        lpfnWndProc: Some(settings_wnd_proc),
        cbClsExtra: 0,
        cbWndExtra: 0,
        hInstance: hinstance,
        hIcon: icon,
        hCursor: cursor,
        hbrBackground: null_mut(),
        lpszMenuName: null(),
        lpszClassName: settings_class.as_ptr(),
    };
    unsafe {
        RegisterClassW(&swc);
    }

    let config = AppConfig::load();
    let (init_x, init_y, init_w, init_h, start_maximized) = unsafe {
        if config.has_saved_bounds() {
            let sx = config.window_x.unwrap();
            let sy = config.window_y.unwrap();
            let saved_rect = RECT {
                left: sx,
                top: sy,
                right: sx.saturating_add(config.window_width),
                bottom: sy.saturating_add(config.window_height),
            };
            let work = monitor_work_area_for_rect(saved_rect);
            let (cx, cy, cw, ch) =
                clamp_window_rect(sx, sy, config.window_width, config.window_height, work);
            (cx, cy, cw, ch, config.window_maximized.unwrap_or(false))
        } else {
            // First launch (or legacy config without saved position): open true maximized
            // with a clean centered normal rect if the user later restores it.
            let work = primary_monitor_work_area();
            let (cx, cy, cw, ch) =
                centered_window_rect(DEFAULT_WINDOW_WIDTH, DEFAULT_WINDOW_HEIGHT, work);
            (cx, cy, cw, ch, true)
        }
    };
    let title = to_wide("Luma  •  Workshop");
    let hwnd = unsafe {
        CreateWindowExW(
            0,
            class_name.as_ptr(),
            title.as_ptr(),
            WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN,
            init_x,
            init_y,
            init_w,
            init_h,
            null_mut(),
            null_mut(),
            hinstance,
            null_mut(),
        )
    };
    if hwnd.is_null() {
        return 1;
    }
    unsafe {
        ShowWindow(
            hwnd,
            if start_maximized {
                SW_SHOWMAXIMIZED
            } else {
                SW_SHOWNORMAL
            },
        );
        UpdateWindow(hwnd);
    }

    unsafe {
        let mut msg: MSG = std::mem::zeroed();
        while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
            let app = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut AppState;
            if !app.is_null() && !(*app).settings_hwnd.is_null() {
                let dialog = (*app).settings_hwnd;
                if msg.message == 0x100 && matches!(msg.wParam, 13 | 27) {
                    let id = windows_sys::Win32::UI::WindowsAndMessaging::GetDlgCtrlID(msg.hwnd)
                        as usize;
                    SendMessageW(
                        dialog,
                        WM_COMMAND,
                        if msg.wParam == 27 || id == IDS_CANCEL {
                            IDS_CANCEL
                        } else {
                            IDS_SIGN_IN
                        },
                        0,
                    );
                    continue;
                }
                if windows_sys::Win32::UI::WindowsAndMessaging::IsDialogMessageW(dialog, &msg) != 0
                {
                    continue;
                }
            }
            if !app.is_null()
                && (*app).settings_hwnd.is_null()
                && msg.message == 0x100
                && msg.wParam == 75
                && windows_sys::Win32::UI::Input::KeyboardAndMouse::GetKeyState(17) < 0
            {
                (*app).switch_tab(ActiveTab::Workshop);
                let edit = (*app).browse.search_edit;
                SetFocus(edit);
                SendMessageW(edit, EM_SETSEL, 0, -1);
                continue;
            }
            if !app.is_null() && msg.message==0x100 && (*app).settings_hwnd.is_null()
                && (*app).active_tab==ActiveTab::Workshop {
                let edit=(*app).browse.page_edit;
                if msg.wParam==71 && GetKeyState(VK_CONTROL as i32)<0 {
                    SetFocus(edit);
                    SendMessageW(edit,EM_SETSEL,0,-1);
                    continue;
                }
                if msg.hwnd==edit && matches!(msg.wParam,13|27) {
                    if msg.wParam==13 { (*app).jump_page(); }
                    else { SetFocus(hwnd); }
                    continue;
                }
            }
            if msg.message == 0x100 && msg.wParam == 13 {
                let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut AppState;
                if !ptr.is_null() && msg.hwnd == (*ptr).browse.search_edit {
                    (*ptr).search();
                    continue;
                }
            }
            if !app.is_null()
                && msg.message == 0x100
                && msg.wParam == 65
                && GetKeyState(VK_CONTROL as i32) < 0
                && GetKeyState(0x12 /* VK_MENU */) >= 0
                && (msg.hwnd == (*app).browse.page_edit
                    || msg.hwnd == (*app).browse.search_edit
                    || msg.hwnd == (*app).url_edit
                    || msg.hwnd == (*app).log_edit)
            {
                SendMessageW(msg.hwnd, EM_SETSEL, 0, -1);
                continue;
            }
            if !app.is_null()
                && (*app).settings_hwnd.is_null()
                && (*app).active_tab == ActiveTab::Downloader
                && msg.message == 0x100
                && msg.hwnd != (*app).url_edit
                && msg.hwnd != (*app).log_edit
            {
                if msg.wParam == 65 && GetKeyState(VK_CONTROL as i32) < 0 {
                    if !(*app).library.is_empty() {
                        (*app).lib_selection.select_all((*app).library.len());
                        InvalidateRect(hwnd, null(), 0);
                        continue;
                    }
                } else if msg.wParam == VK_ESCAPE as usize {
                    if !(*app).lib_selection.is_empty() {
                        (*app).lib_selection.clear();
                        InvalidateRect(hwnd, null(), 0);
                        continue;
                    }
                } else if msg.wParam == VK_DELETE as usize {
                    if !(*app).lib_selection.is_empty() {
                        (*app).delete_selected_wallpapers();
                        InvalidateRect(hwnd, null(), 0);
                        continue;
                    }
                }
            }
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        msg.wParam as i32
    }
}

unsafe fn monitor_work_area_for_rect(r: RECT) -> (i32, i32, i32, i32) {
    let hmon = MonitorFromRect(&r, MONITOR_DEFAULTTONEAREST);
    let mut mi: MONITORINFO = std::mem::zeroed();
    mi.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
    if !hmon.is_null() && GetMonitorInfoW(hmon, &mut mi) != 0 {
        (
            mi.rcWork.left,
            mi.rcWork.top,
            mi.rcWork.right,
            mi.rcWork.bottom,
        )
    } else {
        (0, 0, 1920, 1040)
    }
}

unsafe fn primary_monitor_work_area() -> (i32, i32, i32, i32) {
    let hmon = MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY);
    let mut mi: MONITORINFO = std::mem::zeroed();
    mi.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
    if !hmon.is_null() && GetMonitorInfoW(hmon, &mut mi) != 0 {
        (
            mi.rcWork.left,
            mi.rcWork.top,
            mi.rcWork.right,
            mi.rcWork.bottom,
        )
    } else {
        (0, 0, 1920, 1040)
    }
}

unsafe fn capture_window_bounds(hwnd: HWND) -> Option<(i32, i32, i32, i32, bool)> {
    let mut wp: WINDOWPLACEMENT = std::mem::zeroed();
    wp.length = std::mem::size_of::<WINDOWPLACEMENT>() as u32;
    let has_wp = GetWindowPlacement(hwnd, &mut wp) != 0;
    let zoomed = IsZoomed(hwnd) != 0;
    let iconic = IsIconic(hwnd) != 0;
    let maximized = zoomed || (iconic && has_wp && (wp.flags & WPF_RESTORETOMAXIMIZED) != 0);

    if !zoomed && !iconic {
        let mut wr: RECT = std::mem::zeroed();
        if GetWindowRect(hwnd, &mut wr) != 0 {
            return Some((
                wr.left,
                wr.top,
                wr.right - wr.left,
                wr.bottom - wr.top,
                false,
            ));
        }
    }
    if has_wp {
        let nr = wp.rcNormalPosition;
        // rcNormalPosition is in workspace coordinates; convert to screen coordinates.
        let mut off_x = 0;
        let mut off_y = 0;
        let hmon = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
        let mut mi: MONITORINFO = std::mem::zeroed();
        mi.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
        if !hmon.is_null() && GetMonitorInfoW(hmon, &mut mi) != 0 {
            off_x = mi.rcWork.left - mi.rcMonitor.left;
            off_y = mi.rcWork.top - mi.rcMonitor.top;
        }
        return Some((
            nr.left + off_x,
            nr.top + off_y,
            nr.right - nr.left,
            nr.bottom - nr.top,
            maximized,
        ));
    }
    None
}

unsafe fn enable_dark_titlebar(hwnd: HWND) {
    let dark: i32 = 1;
    let _ = DwmSetWindowAttribute(
        hwnd,
        DWMWA_USE_IMMERSIVE_DARK_MODE as u32,
        &dark as *const i32 as *const c_void,
        std::mem::size_of::<i32>() as u32,
    );
}

unsafe extern "system" fn main_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_CREATE {
        enable_dark_titlebar(hwnd);
        let dpi = {
            let d = GetDpiForWindow(hwnd);
            if d == 0 {
                96
            } else {
                d
            }
        };
        let config = AppConfig::load();
        let steamcmd_path = detect_steamcmd(config.steamcmd_path.as_deref());
        let cached_account = steamcmd_path
            .as_deref()
            .and_then(detect_cached_steam_account);
        let fonts = FontSet::new(dpi);
        let bg_brush = CreateSolidBrush(COL_BG);
        let input_brush = CreateSolidBrush(COL_INPUT_BG);
        let surface_brush = CreateSolidBrush(crate::theme::rgb(25, 30, 40));

        let edit_class = to_wide("EDIT");
        let hinst = GetModuleHandleW(null());

        let url_edit = CreateWindowExW(
            0,
            edit_class.as_ptr(),
            to_wide("").as_ptr(),
            WS_CHILD | WS_VISIBLE | WS_TABSTOP | ES_AUTOHSCROLL as u32,
            0,
            0,
            100,
            24,
            hwnd,
            IDC_URL_EDIT as _,
            hinst,
            null_mut(),
        );
        SendMessageW(
            url_edit,
            0x0030, /* WM_SETFONT */
            fonts.body as WPARAM,
            1,
        );
        windows_sys::Win32::UI::Shell::SetWindowSubclass(url_edit, Some(cue), 1, 0);
        let log_edit = CreateWindowExW(
            0,
            edit_class.as_ptr(),
            to_wide("").as_ptr(),
            WS_CHILD
                | WS_VSCROLL
                | ES_MULTILINE as u32
                | ES_AUTOVSCROLL as u32
                | ES_READONLY as u32,
            0,
            0,
            100,
            80,
            hwnd,
            IDC_LOG_EDIT as _,
            hinst,
            null_mut(),
        );
        SendMessageW(
            log_edit,
            0x0030, /* WM_SETFONT */
            fonts.mono as WPARAM,
            1,
        );
        try_set_window_theme(log_edit, "DarkMode_Explorer");

        use windows_sys::Win32::UI::WindowsAndMessaging::{ES_NUMBER,ES_CENTER};
        let page_edit=CreateWindowExW(0,edit_class.as_ptr(),to_wide("1").as_ptr(),
            WS_CHILD|WS_TABSTOP|ES_NUMBER as u32|ES_CENTER as u32,0,0,54,20,hwnd,IDC_PAGE as _,hinst,null_mut());
        SendMessageW(page_edit,0x0030,fonts.small_semi as WPARAM,1);
        SendMessageW(page_edit,0x00C5,10,0); // EM_SETLIMITTEXT
        let search_edit = CreateWindowExW(
            0,
            edit_class.as_ptr(),
            to_wide("").as_ptr(),
            WS_CHILD | WS_TABSTOP | ES_AUTOHSCROLL as u32,
            0,
            0,
            100,
            24,
            hwnd,
            IDC_SEARCH_EDIT as _,
            hinst,
            null_mut(),
        );
        SendMessageW(
            search_edit,
            0x0030, /* WM_SETFONT */
            fonts.body as WPARAM,
            1,
        );
        windows_sys::Win32::UI::Shell::SetWindowSubclass(search_edit, Some(cue), 2, 0);
        let init_status = if steamcmd_path.is_some() {
            "Click artwork to preview. Esc closes the preview."
        } else {
            "Preparing Steam automatically…"
        };
        let init_tone = if steamcmd_path.is_some() {
            StatusTone::Neutral
        } else {
            StatusTone::Warning
        };

        let mut state = Box::new(AppState {
            pending: None,
            applying: false,
            applying_kind: None,
            hwnd,
            dpi,
            fonts,
            bg_brush,
            input_brush,
            surface_brush,
            url_edit,
            log_edit,
            suppress_url_change: false,
            config,
            steamcmd_path,
            avatar: crate::avatar::load(cached_account.as_deref()),
            cached_account,
            meta_seq: 0,
            last_parsed_id: String::new(),
            fetching_meta: false,
            busy_download: false,
            busy_install: false,
            active_download_id: None,
            cancel_flag: Arc::new(AtomicBool::new(false)),
            progress_fraction: 0.0,
            progress_indeterminate: false,
            progress_phase: 0.0,
            status_text: init_status.to_string(),
            status_tone: init_tone,
            preview: PreviewSource::None,
            preview_thumb: None,
            library: Vec::new(),
            selected_lib_idx: None,
            lib_selection: LibSelection::new(),
            thumb_cache: ThumbnailCache::new(36),
            inflight_thumbs: HashSet::new(),
            failed_art: HashSet::new(),
            scroll_y: 0,
            active_tab: ActiveTab::Downloader,
            browse: BrowseState::new(search_edit,page_edit),
            layout: Layout::default(),
            log_open: false,
            logs: Vec::new(),
            hovered: HitId::None,
            pressed: HitId::None,
            drag_grab: None,
            tracking_mouse: false,
            settings_hwnd: null_mut(),
        });

        if let Some(ref p) = state.steamcmd_path {
            state.push_log(format!("Detected SteamCMD: {}", p.display()));
            if let Some(ref acc) = state
                .config
                .steam_username
                .clone()
                .filter(|s| !s.trim().is_empty())
                .or_else(|| state.cached_account.clone())
            {
                state.push_log(format!("Using saved Steam login: {acc}"));
            }
        } else {
            state.push_log("Preparing Steam for downloads.".to_string());
        }

        state.recompute_layout();
        state.refresh_library();

        // If library already has items (e.g. from SteamCMD cache), select the newest so UI displays it immediately!
        if !state.library.is_empty() {
            state.select_library_item(0);
        }

        state.switch_tab(ActiveTab::Workshop);
        if state.steamcmd_path.is_none() {
            state.start_install_steamcmd();
        }
        windows_sys::Win32::UI::WindowsAndMessaging::SetTimer(hwnd, 2, 300000, None);
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, Box::into_raw(state) as isize);
        let _ = lparam as *const CREATESTRUCTW;
        return 0;
    }

    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut AppState;
    if ptr.is_null() {
        return DefWindowProcW(hwnd, msg, wparam, lparam);
    }
    let state = &mut *ptr;

    match msg {
        WM_GETMINMAXINFO => {
            let mmi = &mut *(lparam as *mut windows_sys::Win32::UI::WindowsAndMessaging::MINMAXINFO);
            mmi.ptMinTrackSize.x = scale(720, state.dpi);
            mmi.ptMinTrackSize.y = scale(560, state.dpi);
            0
        }
        WM_ERASEBKGND => 1,
        n if n==WM_APP+11=>{
         if state.applying{
          state.applying=false;
          let kind = state.applying_kind.take();
          if wparam!=0{
           state.set_status("Wallpaper applied. Close Luma to keep only the tray player.", StatusTone::Success);
          } else {
           let detail = read_luma_import_error();
           let (status_msg, log_msg) = format_apply_error(kind.as_deref(), detail.as_deref());
           state.set_status(&status_msg, StatusTone::Error);
           state.push_log(log_msg);
          }
          InvalidateRect(hwnd,null(),0);
         }0
        }
        n if n==WM_SIGNED_IN=>{
          if let Some((id,app,title,size))=state.pending.take(){state.start_download_for_item(id,app,title,size);}
          InvalidateRect(hwnd,null(),0);0
        }
        0x0113 /* WM_TIMER */ => {
        if wparam==2 && windows_sys::Win32::UI::Input::KeyboardAndMouse::GetFocus()!=state.browse.page_edit && state.drag_grab.is_none() && state.settings_hwnd.is_null() && state.active_tab==ActiveTab::Workshop && !state.browse.loading && state.browse.scroll_y==0 && state.browse.query.page==1 && !state.busy_download && windows_sys::Win32::UI::WindowsAndMessaging::IsIconic(hwnd)==0 {
          let txt=get_window_text(state.browse.search_edit);
          if txt.trim()==state.browse.query.search_text{state.browse.start_fetch(hwnd,state.config.default_app_id.clone(),txt,false);}
        }
            if wparam == TIMER_PROGRESS_ANIM {
                if (state.busy_download || state.busy_install) && state.progress_indeterminate {
                    state.progress_phase = (state.progress_phase + 0.025) % 1.0;
                    if state.active_tab == ActiveTab::Workshop {
                        InvalidateRect(hwnd, &state.browse.layout.footer_bar, 0);
                    } else {
                        InvalidateRect(hwnd, &state.layout.progress_bar, 0);
                    }
                } else {
                    windows_sys::Win32::UI::WindowsAndMessaging::KillTimer(hwnd, TIMER_PROGRESS_ANIM);
                }
            }
            0
        }
        WM_SIZE => {
            if state.drag_grab.take().is_some(){ReleaseCapture();}
            state.recompute_layout();
            InvalidateRect(hwnd, null(), 0);
            0
        }
        WM_DPICHANGED => {
            let new_dpi = (wparam & 0xFFFF) as u32;
            if new_dpi > 0 && new_dpi != state.dpi {
                state.dpi = new_dpi;
                state.fonts.dispose();
                state.fonts = FontSet::new(new_dpi);
                SendMessageW(state.url_edit, 0x0030, state.fonts.body as WPARAM, 1);
                SendMessageW(state.log_edit, 0x0030, state.fonts.mono as WPARAM, 1);
                SendMessageW(state.browse.page_edit,0x0030,state.fonts.small_semi as WPARAM,1);
                SendMessageW(state.browse.search_edit, 0x0030, state.fonts.body as WPARAM, 1);
                state.thumb_cache.clear();
                state.inflight_thumbs.clear();
                state.browse.reset_thumbs();
                state.recompute_layout();
                if let Some(idx) = state.selected_lib_idx {
                    state.select_library_item(idx);
                }
                let suggested = &*(lparam as *const RECT);
                MoveWindow(
                    hwnd,
                    suggested.left,
                    suggested.top,
                    suggested.right - suggested.left,
                    suggested.bottom - suggested.top,
                    1,
                );
                InvalidateRect(hwnd, null(), 0);
            }
            0
        }
        WM_CTLCOLOREDIT | WM_CTLCOLORSTATIC => {
            let hdc = wparam as HDC;
            let ctrl = lparam as HWND;
            if ctrl == state.log_edit {
                SetTextColor(hdc, COL_TEXT_SECONDARY);
            } else {
                SetTextColor(hdc, COL_TEXT_PRIMARY);
            }
            SetBkColor(hdc, COL_INPUT_BG);
            state.input_brush as LRESULT
        }
        WM_COMMAND => {
            let id = wparam & 0xFFFF;
            let code = (wparam >> 16) & 0xFFFF;
            if id==IDC_PAGE {
                match code {
                    0x100 => { PostMessageW(state.browse.page_edit,EM_SETSEL,0,-1); }
                    0x200 => { SetWindowTextW(state.browse.page_edit,to_wide(&state.browse.query.page.to_string()).as_ptr()); }
                    _=>return 0,
                }
                InvalidateRect(hwnd,&state.browse.layout.footer_bar,0);
                return 0;
            }
            if id == IDC_URL_EDIT && code == EN_CHANGE as usize && !state.suppress_url_change {
                let raw = get_window_text(state.url_edit);
                if let Some(parsed) = parse_workshop_input(&raw) {
                    if parsed.item_id != state.last_parsed_id {
                        state.start_fetch_metadata(parsed.item_id, parsed.app_id);
                    }
                } else {
                    state.last_parsed_id.clear();
                }
            }
            0
        }
        WM_CAPTURECHANGED | WM_CANCELMODE => {
            if state.drag_grab.take().is_some(){
                InvalidateRect(hwnd,null(),0);
                if msg==WM_CANCELMODE {ReleaseCapture();}
            }
            return DefWindowProcW(hwnd,msg,wparam,lparam)
        }
        WM_MOUSEMOVE => {
            if state.drag_grab.is_some(){
                state.drag_to((lparam>>16) as i16 as i32);
                return 0;
            }
            if !state.tracking_mouse {
                let mut tme = TRACKMOUSEEVENT {
                    cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                    dwFlags: TME_LEAVE,
                    hwndTrack: hwnd,
                    dwHoverTime: 0,
                };
                TrackMouseEvent(&mut tme);
                state.tracking_mouse = true;
            }
            let x = (lparam & 0xFFFF) as i16 as i32;
            let y = ((lparam >> 16) & 0xFFFF) as i16 as i32;
            let hit = state.hit_test_header(x, y);
            let cursor_hand = if state.active_tab == ActiveTab::Workshop && hit == HitId::None {
                let bh = state.browse.hit_test(x, y, state.dpi, state.busy_download || state.busy_install);
                let changed = bh != state.browse.hovered || state.hovered != HitId::None;
                state.hovered = HitId::None;
                state.browse.hovered = bh;
                if changed {
                    InvalidateRect(hwnd, null(), 0);
                }
                bh != BrowseHit::None
            } else {
                let final_hit = if state.active_tab == ActiveTab::Downloader {
                    state.hit_test(x, y)
                } else {
                    hit
                };
                let changed = final_hit != state.hovered || state.browse.hovered != BrowseHit::None;
                state.hovered = final_hit;
                state.browse.hovered = BrowseHit::None;
                if changed {
                    InvalidateRect(hwnd, null(), 0);
                }
                final_hit != HitId::None
            };
            if cursor_hand {
                let hand = LoadCursorW(null_mut(), IDC_HAND);
                windows_sys::Win32::UI::WindowsAndMessaging::SetCursor(hand);
            } else {
                let arrow = LoadCursorW(null_mut(), IDC_ARROW);
                windows_sys::Win32::UI::WindowsAndMessaging::SetCursor(arrow);
            }
            0
        }
        WM_MOUSELEAVE => {
            state.tracking_mouse = false;
            if state.hovered != HitId::None
                || state.pressed != HitId::None
                || state.browse.hovered != BrowseHit::None
                || state.browse.pressed != BrowseHit::None
            {
                state.hovered = HitId::None;
                state.pressed = HitId::None;
                state.browse.hovered = BrowseHit::None;
                state.browse.pressed = BrowseHit::None;
                InvalidateRect(hwnd, null(), 0);
            }
            0
        }
        WM_LBUTTONDOWN => {
            if let Some(bar)=state.scrollbar(){
                let x=lparam as i16 as i32;
                let y=(lparam>>16) as i16 as i32;
                if bar.hit(x,y,state.dpi){
                    state.pressed=HitId::None;state.browse.pressed=BrowseHit::None;
                    state.hovered=HitId::None;state.browse.hovered=BrowseHit::None;
                    let on_thumb=y>=bar.thumb.top && y<bar.thumb.bottom;
                    let grab=if on_thumb{y-bar.thumb.top}else{(bar.thumb.bottom-bar.thumb.top)/2};
                    state.drag_grab=Some(grab);
                    if !on_thumb{state.drag_to(y);}
                    SetCapture(hwnd);
                    InvalidateRect(hwnd,null(),0);
                    return 0;
                }
            }
            let x = (lparam & 0xFFFF) as i16 as i32;
            let y = ((lparam >> 16) & 0xFFFF) as i16 as i32;
            let hdr_hit = state.hit_test_header(x, y);
            if state.active_tab == ActiveTab::Workshop && hdr_hit == HitId::None {
                state.pressed = HitId::None;
                state.browse.pressed =
                    state.browse.hit_test(x, y, state.dpi, state.busy_download || state.busy_install);
            } else {
                state.browse.pressed = BrowseHit::None;
                state.pressed = if state.active_tab == ActiveTab::Downloader {
                    state.hit_test(x, y)
                } else {
                    hdr_hit
                };
                if state.pressed != HitId::None {
                    SetFocus(hwnd);
                }
            }
            InvalidateRect(hwnd, null(), 0);
            0
        }
        WM_LBUTTONUP => {
            if state.drag_grab.is_some(){
                state.drag_to((lparam>>16) as i16 as i32);
                state.drag_grab=None;
                ReleaseCapture();
                InvalidateRect(hwnd,null(),0);
                return 0;
            }
            let x = (lparam & 0xFFFF) as i16 as i32;
            let y = ((lparam >> 16) & 0xFFFF) as i16 as i32;
            let hdr_hit = state.hit_test_header(x, y);
            let was_main = state.pressed;
            let was_browse = state.browse.pressed;
            state.pressed = HitId::None;
            state.browse.pressed = BrowseHit::None;

            if state.active_tab == ActiveTab::Workshop && hdr_hit == HitId::None {
                let bh = state.browse.hit_test(x, y, state.dpi, state.busy_download || state.busy_install);
                if bh == was_browse && bh != BrowseHit::None {
                    let search_txt = get_window_text(state.browse.search_edit);
                    let app_id = state.config.default_app_id.clone();
                    if bh==BrowseHit::JumpPage {state.jump_page();return 0;}
                    if bh==BrowseHit::SearchBtn {state.search();InvalidateRect(hwnd,null(),0);return 0;}
                    match state.browse.handle_click(hwnd, bh, &app_id, &search_txt) {
                        BrowseAction::None | BrowseAction::Redraw => {}
                        BrowseAction::CancelDownload => {
                            state.cancel_flag.store(true, Ordering::Relaxed);
                            state.set_status("Cancelling…", StatusTone::Warning);
                        }
                        BrowseAction::StartDownload(item) => {
                            state.start_download_for_item(
                                item.item_id,
                                state.config.default_app_id.clone(),
                                item.title,
                                item.file_size,
                            );
                        }
                        BrowseAction::Preview(item) => {
                            let local = state
                                .library
                                .iter()
                                .find(|e| {
                                    !e.is_from_cache
                                        && e.matches_item(&item.item_id, &item.title, item.file_size)
                                })
                                .or_else(|| {
                                    state.library.iter().find(|e| {
                                        e.is_from_cache
                                            && !e.item_id.is_empty()
                                            && e.item_id == item.item_id
                                    })
                                });
                            crate::preview::open(hwnd, &item.title, &item.preview_url, local);
                        }
                        BrowseAction::OpenDetails(item) => {
                            let url = format!(
                                "https://steamcommunity.com/sharedfiles/filedetails/?id={}",
                                item.item_id
                            );
                            shell_open(&url);
                        }
                    }
                }
            } else {
                let hit = if state.active_tab == ActiveTab::Downloader {
                    state.hit_test(x, y)
                } else {
                    hdr_hit
                };
                if hit == was_main && hit != HitId::None {
                    state.handle_click(hit);
                }
            }
            InvalidateRect(hwnd, null(), 0);
            0
        }
        WM_MOUSEWHEEL => {
            if state.drag_grab.is_some(){return 0;}
            let delta = ((wparam >> 16) & 0xFFFF) as i16 as i32;
            let step = scale(56, state.dpi);
            if state.active_tab == ActiveTab::Workshop {
                if state.browse.scroll_by(-(delta / 120) * step) {
                    InvalidateRect(hwnd, null(), 0);
                }
            } else {
                let max_scroll = state.max_scroll_y();
                let next = (state.scroll_y - (delta / 120) * step).clamp(0, max_scroll);
                if next != state.scroll_y {
                    state.scroll_y = next;
                    InvalidateRect(hwnd, null(), 0);
                }
            }
            0
        }
        WM_PAINT => {
            let mut ps: PAINTSTRUCT = std::mem::zeroed();
            let hdc = BeginPaint(hwnd, &mut ps);
            state.paint(hdc);
            EndPaint(hwnd, &ps);
            0
        }
        WM_APP_META_DONE => {
            let data = Box::from_raw(lparam as *mut MetaDoneMsg);
            if data.request_id == state.meta_seq {
                state.fetching_meta = false;
                match data.result {
                    Ok(meta) => {
                        let size_str = if meta.file_size > 0 {
                            format_bytes(meta.file_size)
                        } else {
                            "Unknown size".into()
                        };
                        state.push_log(format!(
                            "Fetched item {} — \"{}\" (App {}, {})",
                            meta.item_id, meta.title, meta.app_id, size_str
                        ));
                        let thumb_url = meta.preview_url.clone();
                        let req_id = data.request_id;
                        let target_w =
                            (state.layout.preview_thumb.right - state.layout.preview_thumb.left).max(160);
                        let target_h =
                            (state.layout.preview_thumb.bottom - state.layout.preview_thumb.top).max(90);
                        state.preview = PreviewSource::Remote(meta);
                        state.preview_thumb = None;
                        state.set_status(if state.preview_local_folder().is_some(){"Already in your library. Use it without downloading again."}else{"Workshop item loaded."},StatusTone::Success);

                        if !thumb_url.is_empty() {
                            let hwnd_raw = hwnd as usize;
                            std::thread::spawn(move || {
                                let bitmap = download_bytes(&thumb_url, 12 * 1024 * 1024)
                                    .ok()
                                    .and_then(|bytes| {
                                        decode_bytes_to_thumbnail(
                                            &bytes,
                                            target_w,
                                            target_h,
                                            COL_THUMB_BG_ARGB,
                                        )
                                    });
                                post_boxed(
                                    hwnd_raw as HWND,
                                    WM_APP_META_THUMB,
                                    MetaThumbMsg {
                                        request_id: req_id,
                                        bitmap,
                                    },
                                );
                            });
                        }
                    }
                    Err(e) => {
                        state.push_log(format!("Metadata lookup warning: {e}"));
                        state.set_status(&e, StatusTone::Warning);
                    }
                }
                InvalidateRect(hwnd, null(), 0);
            }
            0
        }
        WM_APP_META_THUMB => {
            let data = Box::from_raw(lparam as *mut MetaThumbMsg);
            if data.request_id == state.meta_seq {
                state.preview_thumb = data.bitmap;
                InvalidateRect(hwnd, null(), 0);
            }
            0
        }
        WM_APP_PROGRESS => {
            let data = Box::from_raw(lparam as *mut ProgressMsg);
            if data.total > 0 {
                state.progress_indeterminate = false;
                state.progress_fraction = (data.done as f32 / data.total as f32).clamp(0.0, 1.0);
                windows_sys::Win32::UI::WindowsAndMessaging::KillTimer(hwnd, TIMER_PROGRESS_ANIM);
            } else {
                state.progress_indeterminate = true;
            }
            state.status_text = data.text;
            state.status_tone = StatusTone::Info;
            if state.active_tab == ActiveTab::Workshop {
                InvalidateRect(hwnd, &state.browse.layout.footer_bar, 0);
            } else {
                InvalidateRect(hwnd, &state.layout.input_card, 0);
            }
            0
        }
        WM_APP_LOG => {
            let line = Box::from_raw(lparam as *mut String);
            state.push_log(*line);
            0
        }
        WM_APP_STEAMCMD_INSTALLED => {
            let data = Box::from_raw(lparam as *mut SteamCmdInstalledMsg);
            state.busy_install = false;
            windows_sys::Win32::UI::WindowsAndMessaging::KillTimer(hwnd, TIMER_PROGRESS_ANIM);
            match data.result {
                Ok(exe) => {
                    state.config.steamcmd_path = Some(exe.to_string_lossy().to_string());
                    state.config.save();
                    state.cached_account = detect_cached_steam_account(&exe);
                    state.avatar = crate::avatar::load(state.cached_account.as_deref());
                    state.recompute_layout();
                    state.steamcmd_path = Some(exe);
                    state.progress_fraction = 1.0;
                    state.progress_indeterminate = false;
                    state.set_status("Steam is ready. Sign in to download.",StatusTone::Success);
                    if state.pending.is_some(){state.open_settings_dialog();}
                    state.refresh_library();
                }
                Err(e) => {
                    state.progress_fraction = 0.0;
                    state.progress_indeterminate = false;
                    if e == "Cancelled" {
                        state.set_status("SteamCMD setup cancelled.", StatusTone::Warning);
                    } else {
                        state.push_log(format!("SteamCMD setup failed: {e}"));
                        state.set_status(&e, StatusTone::Error);
                    }
                }
            }
            InvalidateRect(hwnd, null(), 0);
            0
        }
        WM_APP_DOWNLOAD_DONE => {
            let data = Box::from_raw(lparam as *mut DownloadDoneMsg);
            state.busy_download = false;
            state.active_download_id = None;
            state.progress_indeterminate = false;
            windows_sys::Win32::UI::WindowsAndMessaging::KillTimer(hwnd, TIMER_PROGRESS_ANIM);
            match data.result {
                Ok(outcome) => {
                    state.progress_fraction = 1.0;
                    state.set_status(
                        &format!(
                            "Downloaded! Saved {} ({}) to {}",
                            outcome.item_id,
                            format_bytes(outcome.total_bytes),
                            outcome.saved_dir.display()
                        ),
                        StatusTone::Success,
                    );
                    state.pending=None;
                    state.refresh_library();
                    if let Some(pos) = state
                        .library
                        .iter()
                        .position(|e| e.item_id == outcome.item_id && !e.is_from_cache)
                    {
                        state.select_library_item(pos);
                        state.set_status("Saved to your library. Select Apply wallpaper to play it.",StatusTone::Success);
                    }
                }
                Err(DownloadError::Cancelled) => {
                    state.progress_fraction = 0.0;
                    state.set_status("Download cancelled.", StatusTone::Warning);
                    state.push_log("Download cancelled by user.".to_string());
                }
                Err(DownloadError::NeedsAuth(msg)) => {
                    state.progress_fraction = 0.0;
                    state.set_status(&msg, StatusTone::Warning);
                    state.push_log(msg.clone());
                    state.open_settings_dialog();
                }
                Err(DownloadError::Failed(msg)) => {
                    state.progress_fraction = 0.0;
                    state.set_status(&msg, StatusTone::Error);
                    state.push_log(msg);
                }
            }
            InvalidateRect(hwnd, null(), 0);
            0
        }
        WM_APP_IMPORT_DONE => {
            let data = Box::from_raw(lparam as *mut ImportDoneMsg);
            match data.result {
                Ok(dest) => {
                    state.set_status(
                        &format!("Copied {} to {}", data.item_id, dest.display()),
                        StatusTone::Success,
                    );
                    state.push_log(format!("Imported {} to {}", data.item_id, dest.display()));
                    state.refresh_library();
                    if let Some(pos) = state
                        .library
                        .iter()
                        .position(|e| e.item_id == data.item_id && !e.is_from_cache)
                    {
                        state.select_library_item(pos);
                    }
                }
                Err(e) => {
                    state.set_status(&format!("Import failed: {e}"), StatusTone::Error);
                    state.push_log(format!("Import failed: {e}"));
                }
            }
            InvalidateRect(hwnd, null(), 0);
            0
        }
        WM_APP_LIB_THUMB => {
            let data = Box::from_raw(lparam as *mut LibThumbMsg);
            state.inflight_thumbs.remove(&data.key);
            if let Some(bmp) = data.bitmap {
                state.thumb_cache.insert(data.key, bmp);
            }else{state.failed_art.insert(data.key);}
            if state.active_tab==ActiveTab::Downloader {InvalidateRect(hwnd,null(),0); }
            0
        }
        WM_APP_BROWSE_DONE => {
            let data = Box::from_raw(lparam as *mut BrowseDoneMsg);
            if state.browse.on_browse_done(*data) && state.active_tab == ActiveTab::Workshop {
                InvalidateRect(hwnd, null(), 0);
            }
            0
        }
        WM_APP_BROWSE_THUMB => {
            let data = Box::from_raw(lparam as *mut BrowseThumbMsg);
            if state.browse.on_thumb_done(hwnd, *data) && state.active_tab == ActiveTab::Workshop {
                InvalidateRect(hwnd, &state.browse.layout.grid_viewport, 0);
            }
            0
        }
        WM_CLOSE => {
            // Persist normal window size, position, and maximized state
            if let Some((x, y, w, h, maximized)) = capture_window_bounds(hwnd) {
                state.config.window_x = Some(x);
                state.config.window_y = Some(y);
                state.config.window_width = w.clamp(720, 3840);
                state.config.window_height = h.clamp(560, 2160);
                state.config.window_maximized = Some(maximized);
                state.config.save();
            }
            // Cancel any running background download cleanly
            state.cancel_flag.store(true, Ordering::Relaxed);
            if !state.settings_hwnd.is_null() {
                DestroyWindow(state.settings_hwnd);
            }
            DestroyWindow(hwnd);
            0
        }
        WM_DESTROY => {
            DeleteObject(state.bg_brush as _);
            DeleteObject(state.input_brush as _);
            DeleteObject(state.surface_brush as _);
            drop(Box::from_raw(ptr));
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
            PostQuitMessage(0);
            0
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

impl AppState {
    unsafe fn jump_page(&mut self) {
        if self.browse.loading || self.browse.page_data.is_none(){return;}
        let edit=self.browse.page_edit;
        let Some(target)=self.browse.target_page(&get_window_text(edit)) else {
            SetFocus(edit);
            SendMessageW(edit,EM_SETSEL,0,-1);
            let total=self.browse.page_data.as_ref().unwrap().total_pages;
            MessageBoxW(self.hwnd,to_wide(&format!("Enter a page from 1 to {total}.")).as_ptr(),to_wide("Go to page").as_ptr(),0x30);
            return;
        };
        SetFocus(self.hwnd);
        if target != self.browse.query.page {
            self.browse.query.page=target;
            self.browse.start_fetch(self.hwnd,self.config.default_app_id.clone(),
                self.browse.query.search_text.clone(),false);
        }
        InvalidateRect(self.hwnd,null(),0);
    }

    fn search(&mut self) {
        let text = get_window_text(self.browse.search_edit);
        if let Some(link) = parse_workshop_input(&text) {
            self.switch_tab(ActiveTab::Downloader);
            self.suppress_url_change = true;
            unsafe {
                SetWindowTextW(self.url_edit, to_wide(&text).as_ptr());
            }
            self.suppress_url_change = false;
            self.start_fetch_metadata(link.item_id, None);
        } else {
            self.browse
                .start_fetch(self.hwnd, self.config.default_app_id.clone(), text, true);
        }
    }
    fn apply_entry(&mut self, entry: &WallpaperEntry) {
        if let Some(ref media) = entry.main_file {
            self.apply_with_kind(media, Some(&entry.wallpaper_type));
        }
    }
    fn apply_with_kind(&mut self, media: &Path, kind: Option<&str>) {
        if self.applying {
            self.set_status("Already preparing a wallpaper…", StatusTone::Info);
            return;
        }
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            FindWindowW, SendMessageTimeoutW, SMTO_ABORTIFHUNG, WM_COPYDATA,
        };
        #[repr(C)]
        struct Message {
            kind: usize,
            size: u32,
            data: *const u16,
        }
        let text: Vec<u16> = media.to_string_lossy().encode_utf16().collect();
        let data = Message {
            kind: 0x4c554d41,
            size: (2 * text.len()) as u32,
            data: text.as_ptr(),
        };
        let mut ok = 0usize;
        let player = unsafe { FindWindowW(to_wide("LumaTray").as_ptr(), null()) };
        if player.is_null() {
            self.set_status(
                "Luma player isn't running. Launch Luma.exe to apply wallpapers.",
                StatusTone::Warning,
            );
            unsafe {
                InvalidateRect(self.hwnd, null(), 0);
            }
            return;
        }
        unsafe {
            SendMessageTimeoutW(
                player,
                WM_COPYDATA,
                self.hwnd as usize,
                &data as *const _ as isize,
                SMTO_ABORTIFHUNG,
                2000,
                &mut ok,
            );
        }
        if ok == 1 {
            self.applying = true;
            let norm = kind.map(|s| s.to_ascii_lowercase());
            self.applying_kind = norm.clone();
            let msg = match norm.as_deref() {
                Some("scene") => "Preparing experimental Scene wallpaper…",
                Some("web") => "Preparing experimental Web wallpaper…",
                _ => "Preparing your wallpaper…",
            };
            self.set_status(msg, StatusTone::Info);
        } else {
            self.set_status(
                "Couldn't apply right now. Wait for any active import and verify the file is inside wallpapers\\.",
                StatusTone::Warning,
            );
        }
        unsafe {
            InvalidateRect(self.hwnd, null(), 0);
        }
    }
    fn active_login_label(&self) -> Option<String> {
        self.config
            .steam_username
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .or_else(|| self.cached_account.clone())
    }

    fn set_status(&mut self, text: &str, tone: StatusTone) {
        self.status_text = text.to_string();
        self.status_tone = tone;
    }

    fn push_log(&mut self, line: String) {
        let clean_text = line.replace('\0', "");
        if self.logs.len() >= 400 {
            self.logs.drain(0..100);
        }
        self.logs.push(clean_text);
        let text = self.logs.join("\r\n");
        let wide = to_wide(&text);
        unsafe {
            SetWindowTextW(self.log_edit, wide.as_ptr());
            let len = GetWindowTextLengthW(self.log_edit);
            SendMessageW(self.log_edit, EM_SETSEL, len as WPARAM, len as LPARAM);
            SendMessageW(self.log_edit, 0x00B7 /* EM_SCROLLCARET */, 0, 0);
        }
    }

    fn recompute_layout(&mut self) {
        let mut rc = RECT {
            left: 0,
            top: 0,
            right: 0,
            bottom: 0,
        };
        unsafe {
            GetClientRect(self.hwnd, &mut rc);
        }
        let d = self.dpi;
        let w = rc.right.max(1);
        let h = rc.bottom.max(1);
        let pad = scale(26, d);
        let rail = crate::browse_ui::rail_width(w,h,d);
        let content_left = rail + pad;
        let inner_w = (w - content_left - pad).max(200);
        let mut l = Layout {
            client_w: w,
            client_h: h,
            ..Layout::default()
        };

        // Header
        let header_h = scale(66, d);
        l.header_rect = RECT {
            left: 0,
            top: 0,
            right: w,
            bottom: header_h,
        };
        let settings_w = scale(
            if self.cached_account.is_some() {
                86
            } else {
                136
            },
            d,
        );
        let pill_h = scale(34, d);
        let pill_y = (header_h - pill_h) / 2;
        l.settings_btn = RECT {
            left: w - pad - settings_w,
            top: pill_y,
            right: w - pad,
            bottom: pill_y + pill_h,
        };
        let pill_w = if self.active_login_label().is_some() {
            scale(136, d)
        } else {
            0
        };
        l.account_btn = RECT {
            left: l.settings_btn.left - scale(8, d) - pill_w,
            top: pill_y,
            right: l.settings_btn.left - scale(8, d),
            bottom: pill_y + pill_h,
        };

        // Segmented top tabs placed after logo/title
        let tab_h = scale(30, d);
        let tab_y = (header_h - tab_h) / 2;
        let tab_x = pad + scale(28, d) + scale(10, d) + scale(80, d);
        let tab1_w = scale(112, d);
        let tab2_w = scale(100, d);
        let tab_pad = scale(3, d);
        l.tab_group = RECT {
            left: tab_x,
            top: tab_y,
            right: tab_x + tab1_w + tab2_w + tab_pad * 2,
            bottom: tab_y + tab_h,
        };
        l.tab_downloader = RECT {
            left: tab_x + tab_pad,
            top: tab_y + tab_pad,
            right: tab_x + tab_pad + tab1_w,
            bottom: tab_y + tab_h - tab_pad,
        };
        l.tab_workshop = RECT {
            left: l.tab_downloader.right,
            top: tab_y + tab_pad,
            right: l.tab_downloader.right + tab2_w,
            bottom: tab_y + tab_h - tab_pad,
        };
        std::mem::swap(&mut l.tab_workshop, &mut l.tab_downloader);

        // Input Card
        let content_top=if rail>0 {scale(8,d)} else {header_h};
        let card_pad = scale(14, d);
        let input_h = scale(34, d);
        let row1_label_y = content_top + scale(10, d) + card_pad;
        let row1_y = row1_label_y + scale(18, d);
        let row3_y = row1_y + input_h + scale(12, d);
        let action_h = scale(36, d);
        let input_card_bottom = row3_y + action_h + card_pad;
        l.input_card = RECT {
            left: content_left,
            top: content_top + scale(10, d),
            right: content_left + inner_w,
            bottom: input_card_bottom,
        };

        let fetch_w = scale(86, d);
        let paste_w = scale(68, d);
        let gap = scale(8, d);
        l.fetch_btn = RECT {
            left: l.input_card.right - card_pad - fetch_w,
            top: row1_y,
            right: l.input_card.right - card_pad,
            bottom: row1_y + input_h,
        };
        l.paste_btn = RECT {
            left: l.fetch_btn.left - gap - paste_w,
            top: row1_y,
            right: l.fetch_btn.left - gap,
            bottom: row1_y + input_h,
        };
        l.url_box = RECT {
            left: l.input_card.left + card_pad,
            top: row1_y,
            right: l.paste_btn.left - gap,
            bottom: row1_y + input_h,
        };

        let dl_w = scale(168, d);
        l.download_btn = RECT {
            left: l.input_card.left + card_pad,
            top: row3_y,
            right: l.input_card.left + card_pad + dl_w,
            bottom: row3_y + action_h,
        };
        let toggle_w = scale(86, d);
        l.toggle_log_btn = RECT {
            left: l.input_card.right - card_pad - toggle_w,
            top: row3_y + scale(5, d),
            right: l.input_card.right - card_pad,
            bottom: row3_y + action_h - scale(5, d),
        };
        l.progress_bar = RECT {
            left: l.download_btn.right + scale(14, d),
            top: row3_y + scale(4, d),
            right: l.toggle_log_btn.left - scale(12, d),
            bottom: row3_y + scale(12, d),
        };

        // Preview card (slightly more compact when Activity Log is expanded)
        let prev_top = l.input_card.bottom + scale(12, d);
        let prev_h = if self.log_open {
            scale(134, d)
        } else {
            scale(160, d)
        };
        l.preview_card = RECT {
            left: content_left,
            top: prev_top,
            right: content_left + inner_w,
            bottom: prev_top + prev_h,
        };
        let thumb_h = prev_h - scale(24, d);
        let thumb_w = (thumb_h * 16) / 9;
        l.preview_thumb = RECT {
            left: l.preview_card.left + card_pad,
            top: l.preview_card.top + scale(12, d),
            right: l.preview_card.left + card_pad + thumb_w,
            bottom: l.preview_card.top + scale(12, d) + thumb_h,
        };
        let btn_y = l.preview_thumb.bottom - scale(28, d);
        let btn_h = scale(28, d);
        let info_x = l.preview_thumb.right + scale(16, d);
        l.preview_open_btn = RECT {
            left: info_x,
            top: btn_y,
            right: info_x + scale(130, d),
            bottom: btn_y + btn_h,
        };
        l.preview_folder_btn = RECT {
            left: l.preview_open_btn.right + gap,
            top: btn_y,
            right: l.preview_open_btn.right + gap + scale(100, d),
            bottom: btn_y + btn_h,
        };
        l.preview_copy_id_btn = RECT {
            left: l.preview_folder_btn.right + gap,
            top: btn_y,
            right: l.preview_folder_btn.right + gap + scale(78, d),
            bottom: btn_y + btn_h,
        };

        // Log panel at bottom (when open)
        let log_h = if self.log_open { scale(112, d) } else { 0 };
        let bottom_reserved = if self.log_open {
            log_h + scale(10, d)
        } else {
            0
        };
        if self.log_open {
            l.log_panel = RECT {
                left: content_left,
                top: h - pad - log_h,
                right: content_left + inner_w,
                bottom: h - pad,
            };
            l.log_clear_btn = RECT {
                left: l.log_panel.right - scale(64, d),
                top: l.log_panel.top + scale(5, d),
                right: l.log_panel.right - scale(8, d),
                bottom: l.log_panel.top + scale(24, d),
            };
            l.log_copy_btn = RECT {
                left: l.log_clear_btn.left - scale(60, d),
                top: l.log_panel.top + scale(5, d),
                right: l.log_clear_btn.left - scale(6, d),
                bottom: l.log_panel.top + scale(24, d),
            };
        }

        // Library card takes remaining vertical space without overlapping the log panel
        let lib_top = l.preview_card.bottom + scale(10, d);
        let lib_bottom = (h - pad - bottom_reserved).max(lib_top + scale(46, d));
        l.lib_card = RECT {
            left: content_left,
            top: lib_top,
            right: content_left + inner_w,
            bottom: lib_bottom,
        };
        l.lib_header = RECT {
            left: l.lib_card.left + card_pad,
            top: l.lib_card.top + scale(10, d),
            right: l.lib_card.right - card_pad,
            bottom: l.lib_card.top + scale(34, d),
        };
        l.lib_refresh_btn = RECT {
            left: l.lib_card.right - card_pad - scale(72, d),
            top: l.lib_card.top + scale(8, d),
            right: l.lib_card.right - card_pad,
            bottom: l.lib_card.top + scale(32, d),
        };
        l.open_out_btn = RECT {
            left: l.lib_refresh_btn.left - scale(116, d),
            right: l.lib_refresh_btn.left - scale(8, d),
            ..l.lib_refresh_btn
        };
        let vp_top = (l.lib_card.top + scale(40, d)).min(l.lib_card.bottom);
        let vp_bottom = (l.lib_card.bottom - scale(8, d)).max(vp_top);
        l.lib_viewport = RECT {
            left: l.lib_card.left + scale(10, d),
            top: vp_top,
            right: l.lib_card.right - scale(14, d),
            bottom: vp_bottom,
        };
        l.lib_row_h = scale(74, d);
        l.lib_row_gap = scale(8, d);
        l.scrollbar_track = RECT {
            left: l.lib_card.right - scale(12, d),
            top: l.lib_viewport.top,
            right: l.lib_card.right - scale(4, d),
            bottom: l.lib_viewport.bottom,
        };

        // Position native child EDIT controls cleanly inside rounded shells
        let ex_pad = scale(10, d);
        let edit_h = scale(20, d);
        let url_ey = l.url_box.top + (input_h - edit_h) / 2 + scale(1, d);
        let show_dl = self.active_tab == ActiveTab::Downloader;
        unsafe {
            if show_dl {
                MoveWindow(
                    self.url_edit,
                    l.url_box.left + ex_pad,
                    url_ey,
                    (l.url_box.right - l.url_box.left - ex_pad * 2).max(20),
                    edit_h,
                    1,
                );
                ShowWindow(self.url_edit, SW_SHOW);
                if self.log_open {
                    MoveWindow(
                        self.log_edit,
                        l.log_panel.left + scale(8, d),
                        l.log_panel.top + scale(28, d),
                        (l.log_panel.right - l.log_panel.left - scale(16, d)).max(20),
                        (l.log_panel.bottom - l.log_panel.top - scale(34, d)).max(20),
                        1,
                    );
                    ShowWindow(self.log_edit, SW_SHOW);
                } else {
                    ShowWindow(self.log_edit, SW_HIDE);
                }
            } else {
                ShowWindow(self.url_edit, SW_HIDE);
                ShowWindow(self.log_edit, SW_HIDE);
            }
        }

        self.browse.recompute_layout(w, h, header_h, d, !show_dl);
        if rail>0 {
            let row=|top:i32| RECT {left:scale(14,d),right:rail-scale(14,d),top,bottom:top+scale(36,d)};
            l.tab_workshop=row(scale(73,d));
            l.tab_downloader=row(scale(114,d));
            l.account_btn=row(h-scale(100,d));
            l.settings_btn=row(h-scale(56,d));
        }
        self.layout = l;
        let max_s = self.max_scroll_y();
        if self.scroll_y > max_s {
            self.scroll_y = max_s;
        }
    }

    fn scrollbar(&self) -> Option<crate::scroll::Scrollbar> {
        let (track, y, max) = if self.active_tab == ActiveTab::Workshop {
            if self.browse.loading || self.browse.error.is_some() {
                return None;
            }
            (
                self.browse.layout.scrollbar_track,
                self.browse.scroll_y,
                self.browse.max_scroll_y(),
            )
        } else {
            (
                self.layout.scrollbar_track,
                self.scroll_y,
                self.max_scroll_y(),
            )
        };
        crate::scroll::Scrollbar::new(track, y, max, self.dpi)
    }
    fn drag_to(&mut self, y: i32) {
        if let (Some(grab), Some(bar)) = (self.drag_grab, self.scrollbar()) {
            let next = bar.offset(y, grab);
            let current = if self.active_tab == ActiveTab::Workshop {
                &mut self.browse.scroll_y
            } else {
                &mut self.scroll_y
            };
            if next != *current {
                *current = next;
                unsafe {
                    InvalidateRect(self.hwnd, null(), 0);
                }
            }
        }
    }
    fn max_scroll_y(&self) -> i32 {
        let count = self.library.len() as i32;
        if count == 0 {
            return 0;
        }
        let total_h = count * self.layout.lib_row_h + (count - 1).max(0) * self.layout.lib_row_gap;
        let view_h = (self.layout.lib_viewport.bottom - self.layout.lib_viewport.top).max(0);
        (total_h - view_h).max(0)
    }

    /// Returns optional rects for (Select all, Clear, Delete (N)) in the library header,
    /// positioned right-to-left beside `open_out_btn`.
    fn lib_header_buttons(&self) -> (Option<RECT>, Option<RECT>, Option<RECT>) {
        if self.library.is_empty() {
            return (None, None, None);
        }
        let d = self.dpi;
        let gap = scale(8, d);
        let top = self.layout.lib_refresh_btn.top;
        let bottom = self.layout.lib_refresh_btn.bottom;
        let mut cursor_right = self.layout.open_out_btn.left - gap;

        let select_all = if !self.lib_selection.is_all_selected(self.library.len()) {
            let w = scale(80, d);
            let r = RECT {
                left: cursor_right - w,
                top,
                right: cursor_right,
                bottom,
            };
            cursor_right = r.left - gap;
            Some(r)
        } else {
            None
        };

        let sel_count = self.lib_selection.len();
        let clear_sel = if sel_count > 0 {
            let w = scale(56, d);
            let r = RECT {
                left: cursor_right - w,
                top,
                right: cursor_right,
                bottom,
            };
            cursor_right = r.left - gap;
            Some(r)
        } else {
            None
        };

        let bulk_del = if sel_count > 0 {
            let w = scale(104, d);
            let r = RECT {
                left: cursor_right - w,
                top,
                right: cursor_right,
                bottom,
            };
            Some(r)
        } else {
            None
        };

        (select_all, clear_sel, bulk_del)
    }

    fn row_rects(&self, idx: usize) -> (RECT, RECT, RECT, RECT, RECT) {
        let d = self.dpi;
        let vp = self.layout.lib_viewport;
        let top = vp.top + (idx as i32) * (self.layout.lib_row_h + self.layout.lib_row_gap)
            - self.scroll_y;
        let row = RECT {
            left: vp.left + scale(2, d),
            top: top + scale(1, d),
            right: vp.right - scale(5, d),
            bottom: top + self.layout.lib_row_h - scale(1, d),
        };
        let check = RECT {
            left: row.left + scale(4, d),
            top: row.top,
            right: row.left + scale(36, d),
            bottom: row.bottom,
        };
        let bh = scale(26, d);
        let by = row.top + (self.layout.lib_row_h - bh) / 2;
        let right = row.right - scale(10, d);
        let del = RECT {
            left: right - scale(58, d),
            top: by,
            right,
            bottom: by + bh,
        };
        let folder = RECT {
            left: del.left - scale(6, d) - scale(62, d),
            top: by,
            right: del.left - scale(6, d),
            bottom: by + bh,
        };
        let action = RECT {
            left: folder.left - scale(6, d) - scale(68, d),
            top: by,
            right: folder.left - scale(6, d),
            bottom: by + bh,
        };
        (row, check, action, folder, del)
    }

    fn switch_tab(&mut self, tab: ActiveTab) {
        if self.active_tab == tab {
            return;
        }
        self.active_tab = tab;
        self.hovered = HitId::None;
        self.pressed = HitId::None;
        self.browse.hovered = BrowseHit::None;
        self.browse.pressed = BrowseHit::None;
        self.browse.set_visible(tab == ActiveTab::Workshop);
        if tab==ActiveTab::Downloader {self.refresh_library();}
        if tab == ActiveTab::Workshop && !self.browse.loaded_once {
            let search = get_window_text(self.browse.search_edit);
            self.browse
                .start_fetch(self.hwnd, self.config.default_app_id.clone(), search, true);
        }
        self.recompute_layout();
    }

    fn hit_test_header(&self, x: i32, y: i32) -> HitId {
        let l = &self.layout;
        if point_in_rect(x, y, l.tab_downloader) {
            return HitId::TabDownloader;
        }
        if point_in_rect(x, y, l.tab_workshop) {
            return HitId::TabWorkshop;
        }
        if point_in_rect(x, y, l.account_btn) && self.active_login_label().is_some() {
            return HitId::AccountBtn;
        }
        if point_in_rect(x, y, l.settings_btn) {
            return HitId::SettingsBtn;
        }
        HitId::None
    }

    fn hit_test(&self, x: i32, y: i32) -> HitId {
        let hdr = self.hit_test_header(x, y);
        if hdr != HitId::None {
            return hdr;
        }
        let l = &self.layout;
        if point_in_rect(x, y, l.account_btn) && self.active_login_label().is_some() {
            return HitId::AccountBtn;
        }
        if point_in_rect(x, y, l.settings_btn) {
            return HitId::SettingsBtn;
        }
        if point_in_rect(x, y, l.paste_btn) {
            return HitId::PasteBtn;
        }
        if point_in_rect(x, y, l.fetch_btn) {
            return HitId::FetchBtn;
        }
        if point_in_rect(x, y, l.open_out_btn) {
            return HitId::OpenOutBtn;
        }
        if point_in_rect(x, y, l.download_btn) {
            return HitId::DownloadBtn;
        }
        if point_in_rect(x, y, l.toggle_log_btn) {
            return HitId::ToggleLogBtn;
        }
        if self.has_preview_actions() {
            let has_folder = self.preview_local_folder().is_some();
            if point_in_rect(x,y,l.preview_thumb) && !matches!(&self.preview,PreviewSource::Local(e) if e.artwork().is_none()) {return HitId::PreviewMedia;}
            if point_in_rect(x, y, l.preview_open_btn) && self.preview_can_open_primary() {
                return HitId::PreviewOpenBtn;
            }
            if has_folder && point_in_rect(x, y, l.preview_folder_btn) {
                return HitId::PreviewFolderBtn;
            }
            let copy_rect = if has_folder {
                l.preview_copy_id_btn
            } else {
                l.preview_folder_btn
            };
            if point_in_rect(x, y, copy_rect) && self.preview_item_id().is_some() {
                return HitId::PreviewCopyIdBtn;
            }
        }
        if point_in_rect(x, y, l.lib_refresh_btn) {
            return HitId::RefreshLibBtn;
        }
        let (select_all_r, clear_sel_r, bulk_del_r) = self.lib_header_buttons();
        if bulk_del_r.is_some_and(|r| point_in_rect(x, y, r)) {
            return HitId::LibBulkDeleteBtn;
        }
        if clear_sel_r.is_some_and(|r| point_in_rect(x, y, r)) {
            return HitId::LibClearSelBtn;
        }
        if select_all_r.is_some_and(|r| point_in_rect(x, y, r)) {
            return HitId::LibSelectAllBtn;
        }
        if self.log_open {
            if point_in_rect(x, y, l.log_copy_btn) {
                return HitId::LogCopyBtn;
            }
            if point_in_rect(x, y, l.log_clear_btn) {
                return HitId::LogClearBtn;
            }
        }
        if point_in_rect(x, y, l.lib_viewport) {
            for idx in 0..self.library.len() {
                let (row, check, action, folder, del) = self.row_rects(idx);
                if row.bottom < l.lib_viewport.top || row.top > l.lib_viewport.bottom {
                    continue;
                }
                if point_in_rect(x, y, del) {
                    return HitId::LibRowDelete(idx);
                }
                if point_in_rect(x, y, folder) {
                    return HitId::LibRowFolder(idx);
                }
                if point_in_rect(x, y, action) {
                    return HitId::LibRowAction(idx);
                }
                if point_in_rect(x, y, check) {
                    return HitId::LibRowCheck(idx);
                }
                if point_in_rect(x, y, row) {
                    return HitId::LibRow(idx);
                }
            }
        }
        HitId::None
    }

    fn has_preview_actions(&self) -> bool {
        !matches!(self.preview, PreviewSource::None)
    }

    fn preview_item_id(&self) -> Option<&str> {
        match &self.preview {
            PreviewSource::Remote(m) => Some(&m.item_id),
            PreviewSource::Local(e) if !e.item_id.is_empty() => Some(&e.item_id),
            _ => None,
        }
    }

    fn preview_local_entry(&self) -> Option<&WallpaperEntry> {
        match &self.preview {
            PreviewSource::Local(e) => Some(e),
            PreviewSource::Remote(m) => self
                .library
                .iter()
                .find(|e| e.matches_item(&m.item_id, &m.title, m.file_size))
                .or_else(|| {
                    self.library
                        .iter()
                        .find(|e| e.is_from_cache && !e.item_id.is_empty() && e.item_id == m.item_id)
                }),
            PreviewSource::None => None,
        }
    }

    fn preview_local_folder(&self) -> Option<PathBuf> {
        self.preview_local_entry().map(|e| e.folder.clone())
    }

    fn preview_can_open_primary(&self) -> bool {
        match &self.preview {
            PreviewSource::Local(_) => true,
            PreviewSource::Remote(m) => {
                self.preview_local_folder().is_some() || !m.item_id.is_empty()
            }
            PreviewSource::None => false,
        }
    }

    fn confirm_sign_out(&mut self) {
        use windows_sys::Win32::UI::WindowsAndMessaging::{IDYES, MB_DEFBUTTON2};
        if self.busy_download || self.busy_install || !self.settings_hwnd.is_null() {
            self.set_status(
                "Finish or cancel the current Steam task before signing out.",
                StatusTone::Warning,
            );
            return;
        }
        let answer = unsafe {
            MessageBoxW(self.hwnd,
            to_wide("Sign out of Steam in Luma?\n\nThis clears all saved Steam logins in Luma. Your wallpapers and the Steam desktop app will stay as they are.").as_ptr(),
            to_wide("Luma · Sign out").as_ptr(),MB_YESNO|MB_DEFBUTTON2)
        };
        if answer != IDYES {
            return;
        }
        if crate::steamcmd::sign_out().is_err() {
            self.set_status(
                "Could not clear the saved login. Close SteamCMD and check folder permissions.",
                StatusTone::Error,
            );
            return;
        }
        self.avatar=None;
        self.cached_account = None;
        self.config.steam_username = None;
        self.pending = None;
        self.active_download_id = None;
        self.progress_fraction = 0.0;
        self.logs.clear();
        unsafe {
            SetWindowTextW(self.log_edit, to_wide("").as_ptr());
        }
        self.config.save();
        self.hovered = HitId::None;
        self.recompute_layout();
        self.set_status(
            "Signed out of Steam in Luma. You can still browse and use saved wallpapers.",
            StatusTone::Success,
        );
        unsafe {
            InvalidateRect(self.hwnd, null(), 0);
        }
    }

    fn handle_click(&mut self, hit: HitId) {
        match hit {
            HitId::None => {}
            HitId::TabDownloader => self.switch_tab(ActiveTab::Downloader),
            HitId::TabWorkshop => self.switch_tab(ActiveTab::Workshop),
            HitId::SettingsBtn if self.active_login_label().is_some() => self.confirm_sign_out(),
            HitId::AccountBtn | HitId::SettingsBtn => {
                self.pending = None;
                self.open_settings_dialog();
            }
            HitId::PasteBtn => {
                if let Some(text) = read_clipboard_text(self.hwnd) {
                    let clean = text.trim().to_string();
                    self.suppress_url_change = true;
                    unsafe {
                        SetWindowTextW(self.url_edit, to_wide(&clean).as_ptr());
                    }
                    self.suppress_url_change = false;
                    if let Some(parsed) = parse_workshop_input(&clean) {
                        self.start_fetch_metadata(parsed.item_id, parsed.app_id);
                    } else {
                        self.set_status(
                            "Clipboard text doesn't look like a Workshop URL or ID.",
                            StatusTone::Warning,
                        );
                    }
                } else {
                    self.set_status("Clipboard is empty.", StatusTone::Warning);
                }
            }
            HitId::FetchBtn => {
                let raw = get_window_text(self.url_edit);
                if let Some(parsed) = parse_workshop_input(&raw) {
                    self.start_fetch_metadata(parsed.item_id, parsed.app_id);
                } else {
                    self.set_status(
                        "Paste a valid Steam Workshop link or item ID first.",
                        StatusTone::Warning,
                    );
                }
            }
            HitId::OpenOutBtn => {
                let dir = self.config.save_path_buf();
                let _ = std::fs::create_dir_all(&dir);
                shell_open(&dir.to_string_lossy());
            }
            HitId::DownloadBtn => {
                if self.busy_download || self.busy_install {
                    self.cancel_flag.store(true, Ordering::Relaxed);
                    self.set_status("Cancelling…", StatusTone::Warning);
                } else {
                    self.start_download();
                }
            }
            HitId::ToggleLogBtn => {
                self.log_open = !self.log_open;
                self.recompute_layout();
            }
            HitId::PreviewMedia => unsafe {
                match &self.preview {
                    PreviewSource::Local(e) => crate::preview::open(self.hwnd,&e.title,"",Some(e)),
                    PreviewSource::Remote(m) => {
                        let entry=self.preview_local_folder().and_then(|dir| crate::library::inspect_wallpaper_folder(&dir,false));
                        crate::preview::open(self.hwnd,&m.title,&m.preview_url,entry.as_ref());
                    }
                    PreviewSource::None=>{}
                }
            },
            HitId::PreviewOpenBtn => match &self.preview.clone() {
                PreviewSource::Local(e) => {
                    if !e.playable() {
                        shell_open(&e.folder.to_string_lossy());
                    } else if e.is_from_cache {
                        self.import_entry(e.clone());
                    } else if e.main_file.is_some() {
                        self.apply_entry(e);
                    } else {
                        shell_open(&e.folder.to_string_lossy());
                    }
                }
                PreviewSource::Remote(m) => {
                    if let Some(entry) = self.preview_local_entry().cloned() {
                        if entry.is_from_cache {
                            self.import_entry(entry);
                        } else if entry.playable() && entry.main_file.is_some() {
                            self.apply_entry(&entry);
                        } else {
                            shell_open(&entry.folder.to_string_lossy());
                        }
                    } else if let Some(dir) =
                        find_existing_item_folder(&self.config.save_path_buf(), &m.item_id)
                    {
                        if let Some(entry) = crate::library::inspect_wallpaper_folder(&dir, false) {
                            if entry.playable() && entry.main_file.is_some() {
                                self.apply_entry(&entry);
                                return;
                            }
                        }
                        shell_open(&dir.to_string_lossy());
                    } else {
                        shell_open(&format!(
                            "https://steamcommunity.com/sharedfiles/filedetails/?id={}",
                            m.item_id
                        ));
                    }
                }
                PreviewSource::None => {}
            },
            HitId::PreviewFolderBtn => {
                if let Some(folder) = self.preview_local_folder() {
                    shell_open(&folder.to_string_lossy());
                }
            }
            HitId::PreviewCopyIdBtn => {
                if let Some(id) = self.preview_item_id().map(str::to_string) {
                    write_clipboard_text(self.hwnd, &id);
                    self.set_status(&format!("Copied Workshop ID {id}"), StatusTone::Success);
                }
            }
            HitId::RefreshLibBtn => {
                self.thumb_cache.clear();
                self.inflight_thumbs.clear();
                self.failed_art.clear();
                self.refresh_library();
                self.set_status("Library refreshed.", StatusTone::Neutral);
            }
            HitId::LibSelectAllBtn => {
                self.lib_selection.select_all(self.library.len());
            }
            HitId::LibClearSelBtn => {
                self.lib_selection.clear();
            }
            HitId::LibBulkDeleteBtn => {
                self.delete_selected_wallpapers();
            }
            HitId::LogCopyBtn => {
                write_clipboard_text(self.hwnd, &self.logs.join("\r\n"));
                self.set_status("Copied activity log to clipboard.", StatusTone::Success);
            }
            HitId::LogClearBtn => {
                self.logs.clear();
                unsafe {
                    SetWindowTextW(self.log_edit, to_wide("").as_ptr());
                }
            }
            HitId::LibRowCheck(idx) => {
                let shift_down = unsafe { GetKeyState(VK_SHIFT as i32) < 0 };
                if shift_down {
                    self.lib_selection.select_range(
                        idx,
                        self.library.len(),
                        self.selected_lib_idx,
                        true,
                    );
                } else {
                    self.lib_selection.toggle(idx, self.library.len());
                }
            }
            HitId::LibRow(idx) => {
                let ctrl_down = unsafe { GetKeyState(VK_CONTROL as i32) < 0 };
                let shift_down = unsafe { GetKeyState(VK_SHIFT as i32) < 0 };
                if shift_down {
                    self.lib_selection.select_range(
                        idx,
                        self.library.len(),
                        self.selected_lib_idx,
                        ctrl_down,
                    );
                    self.select_library_item(idx);
                } else if ctrl_down {
                    let now_selected = self.lib_selection.toggle(idx, self.library.len());
                    if now_selected {
                        self.select_library_item(idx);
                    }
                } else {
                    self.select_library_item(idx);
                    self.lib_selection.set_anchor(idx, self.library.len());
                }
            }
            HitId::LibRowFolder(idx) => {
                if let Some(entry) = self.library.get(idx) {
                    shell_open(&entry.folder.to_string_lossy());
                }
            }
            HitId::LibRowAction(idx) => {
                self.select_library_item(idx);
                if let Some(entry) = self.library.get(idx).cloned() {
                    if !entry.playable() {
                        shell_open(&entry.folder.to_string_lossy());
                    } else if entry.is_from_cache {
                        self.import_entry(entry);
                    } else if entry.main_file.is_some() {
                        self.apply_entry(&entry);
                    } else {
                        shell_open(&entry.folder.to_string_lossy());
                    }
                }
            }
            HitId::LibRowDelete(idx) => {
                if let Some(entry) = self.library.get(idx).cloned() {
                    let noun = if entry.loose {
                        "file"
                    } else {
                        "project folder"
                    };
                    let msg = to_wide(&format!(
                        "Permanently delete this {noun}?\n\n{}\n{}",
                        entry.title,
                        entry.key().display()
                    ));
                    let title = to_wide("Delete Wallpaper");
                    let resp = unsafe {
                        MessageBoxW(
                            self.hwnd,
                            msg.as_ptr(),
                            title.as_ptr(),
                            MB_YESNO | MB_ICONWARNING,
                        )
                    };
                    if resp == 6
                    /* IDYES */
                    {
                        unsafe { crate::preview::close(self.hwnd) };
                        match entry.delete() {
                            Ok(_) => {
                                self.push_log(format!("Deleted {}", entry.key().display()));
                                self.set_status(
                                    if entry.loose {
                                        "Deleted wallpaper file."
                                    } else {
                                        "Deleted wallpaper folder."
                                    },
                                    StatusTone::Neutral,
                                );
                                if self.selected_lib_idx == Some(idx) {
                                    self.selected_lib_idx = None;
                                }
                                if matches!(&self.preview, PreviewSource::Local(p) if p.key() == entry.key())
                                {
                                    self.preview = PreviewSource::None;
                                    self.preview_thumb = None;
                                }
                                self.refresh_library();
                            }
                            Err(e) => {
                                self.set_status(&format!("Delete failed: {e}"), StatusTone::Error);
                            }
                        }
                    }
                }
            }
        }
    }

    fn delete_selected_wallpapers(&mut self) {
        let entries: Vec<WallpaperEntry> = self
            .lib_selection
            .indices()
            .into_iter()
            .filter_map(|i| self.library.get(i).cloned())
            .collect();
        if entries.is_empty() {
            return;
        }
        let count = entries.len();
        let total_bytes: u64 = entries
            .iter()
            .fold(0u64, |acc, e| acc.saturating_add(e.size_bytes));
        let mut preview_names = String::new();
        for entry in entries.iter().take(5) {
            preview_names.push_str(&format!("• {}\n", entry.title));
        }
        if count > 5 {
            preview_names.push_str(&format!("… and {} more\n", count - 5));
        }
        let body = if count == 1 {
            format!(
                "Permanently delete this file or project folder? ({})\n\n{}\n{}",
                format_bytes(total_bytes),
                entries[0].title,
                entries[0].key().display()
            )
        } else {
            format!(
                "Delete {} selected wallpapers permanently? ({})\n\n{}\nThis deletes each selected file or entire project folder from disk.",
                count,
                format_bytes(total_bytes),
                preview_names
            )
        };
        let msg = to_wide(&body);
        let title = to_wide(if count == 1 {
            "Delete Wallpaper"
        } else {
            "Delete Selected Wallpapers"
        });
        let resp = unsafe {
            MessageBoxW(
                self.hwnd,
                msg.as_ptr(),
                title.as_ptr(),
                MB_YESNO | MB_ICONWARNING,
            )
        };
        if resp != 6
        /* IDYES */
        {
            return;
        }

        unsafe { crate::preview::close(self.hwnd) };
        let mut deleted = 0usize;
        let mut failed = 0usize;
        for entry in &entries {
            match entry.delete() {
                Ok(_) => {
                    deleted += 1;
                    self.push_log(format!("Deleted {}", entry.key().display()));
                    if matches!(&self.preview, PreviewSource::Local(p) if p.key() == entry.key())
                    {
                        self.preview = PreviewSource::None;
                        self.preview_thumb = None;
                    }
                }
                Err(e) => {
                    failed += 1;
                    self.push_log(format!(
                        "Failed to delete {}: {e}",
                        entry.key().display()
                    ));
                }
            }
        }

        self.lib_selection.clear();
        self.selected_lib_idx = None;
        self.refresh_library();

        if failed == 0 {
            let noun = if deleted == 1 { "wallpaper" } else { "wallpapers" };
            self.set_status(
                &format!("Deleted {deleted} {noun}."),
                StatusTone::Neutral,
            );
        } else {
            self.set_status(
                &format!("Deleted {deleted}, failed {failed} (see Activity Log)."),
                StatusTone::Error,
            );
        }
    }

    fn start_fetch_metadata(&mut self, item_id: String, hint_app_id: Option<String>) {
        self.meta_seq = self.meta_seq.wrapping_add(1);
        let seq = self.meta_seq;
        self.last_parsed_id = item_id.clone();
        self.fetching_meta = true;
        self.selected_lib_idx = None;
        self.set_status(
            &format!("Fetching info for item {item_id}…"),
            StatusTone::Info,
        );

        let fallback_app = hint_app_id.unwrap_or_else(|| self.config.default_app_id.clone());
        let hwnd_raw = self.hwnd as usize;
        std::thread::spawn(move || {
            let result = fetch_workshop_details(&item_id).map(|mut m| {
                if m.app_id.is_empty() {
                    m.app_id = fallback_app;
                }
                m
            });
            post_boxed(
                hwnd_raw as HWND,
                WM_APP_META_DONE,
                MetaDoneMsg {
                    request_id: seq,
                    result,
                },
            );
        });
    }

    fn start_install_steamcmd(&mut self) {
        if self.busy_download || self.busy_install {
            return;
        }
        self.busy_install = true;
        self.cancel_flag = Arc::new(AtomicBool::new(false));
        let cancel = Arc::clone(&self.cancel_flag);
        self.progress_indeterminate = true;
        self.progress_fraction = 0.0;
        self.progress_phase = 0.0;
        unsafe {
            windows_sys::Win32::UI::WindowsAndMessaging::SetTimer(
                self.hwnd,
                TIMER_PROGRESS_ANIM,
                33,
                None,
            );
        }
        self.set_status("Installing official SteamCMD…", StatusTone::Info);

        let dest = default_install_dir();
        let hwnd_raw = self.hwnd as usize;
        std::thread::spawn(move || {
            let result = install_steamcmd(
                &dest,
                &cancel,
                |line| post_boxed(hwnd_raw as HWND, WM_APP_LOG, line),
                |done, total, text| {
                    post_boxed(
                        hwnd_raw as HWND,
                        WM_APP_PROGRESS,
                        ProgressMsg { done, total, text },
                    );
                },
            );
            post_boxed(
                hwnd_raw as HWND,
                WM_APP_STEAMCMD_INSTALLED,
                SteamCmdInstalledMsg { result },
            );
        });
    }

    fn start_download(&mut self) {
        let raw = get_window_text(self.url_edit);
        let parsed = parse_workshop_input(&raw);

        let (item_id, app_id, title, expected_bytes) = if let Some(p) = parsed {
            match &self.preview {
                PreviewSource::Remote(m) if m.item_id == p.item_id => (
                    m.item_id.clone(),
                    p.app_id.unwrap_or_else(|| m.app_id.clone()),
                    m.title.clone(),
                    m.file_size,
                ),
                _ => (
                    p.item_id.clone(),
                    p.app_id
                        .unwrap_or_else(|| self.config.default_app_id.clone()),
                    p.item_id,
                    0,
                ),
            }
        } else {
            self.set_status(
                "Paste a valid Steam Workshop link, WorkshopFetch URL, or item ID first.",
                StatusTone::Warning,
            );
            return;
        };

        self.start_download_for_item(item_id, app_id, title, expected_bytes);
    }

    fn start_download_for_item(
        &mut self,
        item_id: String,
        app_id: String,
        title: String,
        expected_bytes: u64,
    ) {
        if self.busy_download || self.busy_install {
            self.set_status(
                "A download is already in progress. Wait for it to finish or click Cancel.",
                StatusTone::Warning,
            );
            return;
        }

        if app_id != "431960" || item_id.is_empty() || !item_id.bytes().all(|c| c.is_ascii_digit())
        {
            self.set_status("Choose a Wallpaper Engine item.", StatusTone::Error);
            return;
        }
        if let Some(e) = self
            .library
            .iter()
            .find(|e| e.matches_item(&item_id, &title, expected_bytes))
            .cloned()
        {
            if e.playable() && e.main_file.is_some() {
                self.apply_entry(&e);
            } else {
                shell_open(&e.folder.to_string_lossy());
            }
            return;
        }
        self.pending = Some((
            item_id.clone(),
            app_id.clone(),
            title.clone(),
            expected_bytes,
        ));
        let Some(steamcmd_exe) = self.steamcmd_path.clone() else {
            self.start_install_steamcmd();
            return;
        };
        if !self.settings_hwnd.is_null() {
            self.set_status("Complete Steam sign-in first.", StatusTone::Info);
            return;
        }
        if self.active_login_label().is_none() {
            self.open_settings_dialog();
            return;
        }
        let dest_root_str = self.config.save_dir.clone();
        self.busy_download = true;
        self.active_download_id = Some(item_id.clone());
        self.cancel_flag = Arc::new(AtomicBool::new(false));
        let cancel = Arc::clone(&self.cancel_flag);
        self.progress_fraction = 0.0;
        self.progress_indeterminate = true;
        self.progress_phase = 0.0;
        unsafe {
            windows_sys::Win32::UI::WindowsAndMessaging::SetTimer(
                self.hwnd,
                TIMER_PROGRESS_ANIM,
                33,
                None,
            );
        }
        self.set_status(&format!("Starting download for {title}…"), StatusTone::Info);

        let req = DownloadRequest {
            steamcmd_exe,
            app_id,
            item_id,
            title,
            expected_bytes,
            dest_root: PathBuf::from(dest_root_str),
            naming: self.config.folder_naming,
            keep_cache: self.config.keep_steamcmd_cache,
            steam_username: self.active_login_label(),
        };

        let hwnd_raw = self.hwnd as usize;
        std::thread::spawn(move || {
            let result = download_workshop_item(
                &req,
                &cancel,
                |line| post_boxed(hwnd_raw as HWND, WM_APP_LOG, line),
                |done, total, text| {
                    post_boxed(
                        hwnd_raw as HWND,
                        WM_APP_PROGRESS,
                        ProgressMsg { done, total, text },
                    );
                },
            );
            post_boxed(
                hwnd_raw as HWND,
                WM_APP_DOWNLOAD_DONE,
                DownloadDoneMsg { result },
            );
        });
    }

    fn import_entry(&mut self, entry: WallpaperEntry) {
        let dest_root = self.config.save_path_buf();
        let naming = self.config.folder_naming;
        let title = entry.title.clone();
        let item_id = if entry.item_id.is_empty() {
            entry
                .folder
                .file_name()
                .map(|s| s.to_string_lossy().to_string())
                .unwrap_or_else(|| "wallpaper".into())
        } else {
            entry.item_id.clone()
        };
        let src = entry.folder.clone();
        self.set_status(
            &format!("Moving {item_id} to your folder…"),
            StatusTone::Info,
        );
        let hwnd_raw = self.hwnd as usize;
        let move_only = !self.config.keep_steamcmd_cache;
        std::thread::spawn(move || {
            let result =
                import_existing_folder(&src, &dest_root, naming, &title, &item_id, move_only);
            post_boxed(
                hwnd_raw as HWND,
                WM_APP_IMPORT_DONE,
                ImportDoneMsg { item_id, result },
            );
        });
    }

    fn refresh_library(&mut self) {
        let mut items = scan_directory(&self.config.save_path_buf(), false);
        let mut seen_ids: HashSet<String> = items
            .iter()
            .filter(|e| !e.item_id.is_empty())
            .map(|e| e.item_id.clone())
            .collect();

        // Also surface existing SteamCMD cached wallpapers so users see them immediately!
        if let Some(ref exe) = self.steamcmd_path {
            let cache_dir = workshop_content_dir(exe, &self.config.default_app_id);
            if cache_dir.is_dir() {
                for cached in scan_directory(&cache_dir, true) {
                    if !cached.item_id.is_empty() && seen_ids.contains(&cached.item_id) {
                        continue;
                    }
                    if !cached.item_id.is_empty() {
                        seen_ids.insert(cached.item_id.clone());
                    }
                    items.push(cached);
                }
            }
        }

        let old_paths: Vec<PathBuf> = self.library.iter().map(|e| e.key().to_owned()).collect();
        let new_paths: Vec<PathBuf> = items.iter().map(|e| e.key().to_owned()).collect();
        self.lib_selection.retain_by_paths(&old_paths, &new_paths);

        let selected=self.selected_lib_idx.and_then(|i|old_paths.get(i)).and_then(|old|new_paths.iter().position(|p|p==old));
        self.library=items;
        self.selected_lib_idx=selected;
        if matches!(self.preview,PreviewSource::Local(_)) {
            if let Some(i)=selected { self.select_library_item(i); }
            else { self.preview=PreviewSource::None; self.preview_thumb=None; }
        }
        let max_s = self.max_scroll_y();
        if self.scroll_y > max_s {
            self.scroll_y = max_s;
        }
    }

    fn select_library_item(&mut self, idx: usize) {
        let Some(entry) = self.library.get(idx).cloned() else {
            return;
        };
        self.selected_lib_idx = Some(idx);
        let target_w = (self.layout.preview_thumb.right - self.layout.preview_thumb.left).max(160);
        let target_h = (self.layout.preview_thumb.bottom - self.layout.preview_thumb.top).max(90);
        self.preview_thumb = entry
            .preview_file
            .as_deref()
            .and_then(|p| library_thumbnail(p, target_w, target_h, COL_THUMB_BG_ARGB));
        self.preview = PreviewSource::Local(entry);
    }

    fn ensure_row_thumb(&mut self, entry: &WallpaperEntry, tw: i32, th: i32) {
        let Some(path) = entry.artwork() else {
            return;
        };
        let key = format!("{}|{}x{}", path.display(), tw, th);
        if self.inflight_thumbs.len()>=2 || self.failed_art.contains(&key) || self.thumb_cache.get(&key).is_some() || self.inflight_thumbs.contains(&key) {
            return;
        }
        self.inflight_thumbs.insert(key.clone());
        let p = path.clone();
        let hwnd_raw = self.hwnd as usize;
        std::thread::spawn(move || {
            let bitmap = crate::image_util::library_thumbnail(&p,tw,th,COL_THUMB_BG_ARGB);
            post_boxed(
                hwnd_raw as HWND,
                WM_APP_LIB_THUMB,
                LibThumbMsg { key, bitmap },
            );
        });
    }

    fn open_settings_dialog(&mut self) {
        if self.busy_download || self.busy_install {
            return;
        }
        if self.steamcmd_path.is_none() {
            self.start_install_steamcmd();
            return;
        }
        if !self.settings_hwnd.is_null() {
            unsafe { SetFocus(self.settings_hwnd) };
            return;
        }
        let class_name = to_wide("LumaWorkshopSettings");
        let title = to_wide("Luma  ·  Steam");
        let hinst = unsafe { GetModuleHandleW(null()) };
        let d = self.dpi;
        let dw = scale(458, d);
        let dh = scale(358, d);
        let mut pr = RECT {
            left: 0,
            top: 0,
            right: 0,
            bottom: 0,
        };
        unsafe { GetWindowRect(self.hwnd, &mut pr) };
        let sx = pr.left + ((pr.right - pr.left) - dw) / 2;
        let sy = pr.top + ((pr.bottom - pr.top) - dh) / 2;

        let hwnd = unsafe {
            CreateWindowExW(
                WS_EX_DLGMODALFRAME,
                class_name.as_ptr(),
                title.as_ptr(),
                WS_CAPTION | WS_SYSMENU | WS_VISIBLE | WS_CLIPCHILDREN,
                sx,
                sy,
                dw,
                dh,
                self.hwnd,
                null_mut(),
                hinst,
                self as *mut AppState as *mut c_void,
            )
        };
        if !hwnd.is_null() {
            self.settings_hwnd = hwnd;
            unsafe {
                EnableWindow(self.hwnd, 0);
                SetFocus(windows_sys::Win32::UI::WindowsAndMessaging::GetDlgItem(
                    hwnd,
                    IDS_USER_EDIT as _,
                ));
            };
        }
    }

    fn paint(&mut self, screen_dc: HDC) {
        let w = self.layout.client_w.max(1);
        let h = self.layout.client_h.max(1);
        let d = self.dpi;

        unsafe {
            let mem_dc = CreateCompatibleDC(screen_dc);
            let bmp = CreateCompatibleBitmap(screen_dc, w, h);
            let old_bmp = SelectObject(mem_dc, bmp as _);

            // Background fill
            let full = RECT {
                left: 0,
                top: 0,
                right: w,
                bottom: h,
            };
            FillRect(mem_dc, &full, self.bg_brush);

            if let Some(canvas) = GpCanvas::from_hdc(mem_dc) {
                self.paint_header(mem_dc, &canvas, d);
                if self.active_tab == ActiveTab::Downloader {
                    self.paint_input_card(mem_dc, &canvas, d);
                    self.paint_preview_card(mem_dc, &canvas, d);
                    self.paint_library_card(mem_dc, &canvas, d);
                    if self.log_open {
                        self.paint_log_panel(mem_dc, &canvas, d);
                    }
                } else {
                    let page_items = self
                        .browse
                        .page_data
                        .as_ref()
                        .map(|p| p.items.as_slice())
                        .unwrap_or(&[]);
                    let saved_states = compute_saved_states(&self.library, page_items);
                    let status_col = match self.status_tone {
                        StatusTone::Neutral => COL_TEXT_SECONDARY,
                        StatusTone::Info => COL_ACCENT_TEXT,
                        StatusTone::Success => COL_SUCCESS,
                        StatusTone::Warning => COL_WARNING,
                        StatusTone::Error => COL_DANGER,
                    };
                    let browse_status = if !self.busy_download
                        && !self.busy_install
                        && self.status_text.starts_with("Ready — paste")
                    {
                        "Downloads appear in your library."
                    } else {
                        self.status_text.as_str()
                    };
                    self.browse.paint(
                        self.hwnd,
                        mem_dc,
                        &canvas,
                        &self.fonts,
                        d,
                        &saved_states,
                        self.active_download_id.as_deref(),
                        self.busy_download || self.busy_install,
                        self.progress_fraction,
                        self.progress_indeterminate,
                        self.progress_phase,
                        browse_status,
                        status_col,
                    );
                }
                if let Some(bar) = self.scrollbar() {
                    bar.draw(&canvas, d, self.drag_grab.is_some());
                }
            }

            BitBlt(screen_dc, 0, 0, w, h, mem_dc, 0, 0, SRCCOPY);
            SelectObject(mem_dc, old_bmp);
            DeleteObject(bmp as _);
            DeleteDC(mem_dc);
        }
    }

    fn paint_header(&self, hdc: HDC, canvas: &GpCanvas, d: u32) {
        let l = &self.layout;
        let pad = scale(26, d);
        let rail=self.browse.layout.rail;
        if rail>0 {
            canvas.fill_round_rect(RECT{left:0,top:0,right:rail,bottom:l.client_h},0.5,crate::theme::COL_SURFACE_ARGB);
            canvas.fill_round_rect(RECT{left:rail-1,top:0,right:rail,bottom:l.client_h},0.5,COL_BORDER_SUBTLE_ARGB);
        }
        let logo_sz = scale(28, d);
        let logo_y = (l.header_rect.bottom - logo_sz) / 2;
        unsafe {
            use windows_sys::Win32::UI::WindowsAndMessaging::{DrawIconEx, DI_NORMAL};
            DrawIconEx(
                hdc,
                pad,
                logo_y,
                LoadIconW(GetModuleHandleW(null()), 1usize as _),
                logo_sz,
                logo_sz,
                0,
                null_mut(),
                DI_NORMAL,
            );
        }

        let title_x = pad + logo_sz + scale(10, d);
        let title_rect = RECT {
            left: title_x,
            top: 0,
            right: if rail>0 {rail} else {l.account_btn.left - scale(12,d)},
            bottom: l.header_rect.bottom,
        };
        draw_text(
            hdc,
            self.fonts.title,
            "Luma",
            title_rect,
            COL_TEXT_PRIMARY,
            DT_LEFT | DT_VCENTER | DT_SINGLELINE,
        );

        for (rect, label, tab, hit) in [
            (
                l.tab_workshop,
                "Workshop",
                ActiveTab::Workshop,
                HitId::TabWorkshop,
            ),
            (
                l.tab_downloader,
                "Library",
                ActiveTab::Downloader,
                HitId::TabDownloader,
            ),
        ] {
            let active = self.active_tab == tab;
            if rail>0 {
                if active || self.hovered==hit {
                    canvas.fill_round_rect(rect,scale(7,d) as f32,if active {crate::theme::argb(255,41,74,67)} else {crate::theme::COL_SURFACE_ALT_ARGB});
                }
                use crate::theme::{SidebarIcon, argb};
                canvas.sidebar_icon(rect,if tab==ActiveTab::Workshop {SidebarIcon::Explore} else {SidebarIcon::Books},
                    if active {argb(255,161,236,211)} else {argb(255,183,192,200)},d);
                draw_text(hdc,self.fonts.body_semi,label,RECT{left:rect.left+scale(40,d),..rect},COL_TEXT_PRIMARY,DT_LEFT|DT_VCENTER|DT_SINGLELINE);
                continue;
            }
            draw_text(
                hdc,
                self.fonts.body_semi,
                label,
                rect,
                if active || self.hovered == hit {
                    COL_TEXT_PRIMARY
                } else {
                    COL_TEXT_MUTED
                },
                DT_CENTER | DT_VCENTER | DT_SINGLELINE,
            );
            if active {
                let width = measure_text_width(hdc, self.fonts.body_semi, label);
                let x = (rect.left + rect.right - width) / 2;
                canvas.fill_round_rect(
                    RECT {
                        left: x,
                        top: l.header_rect.bottom - scale(3, d),
                        right: x + width,
                        bottom: l.header_rect.bottom,
                    },
                    1.,
                    crate::theme::argb(255, 155, 213, 194),
                );
            }
        }
        let signed = self.active_login_label().is_some();
        if rail>0 {
            use crate::theme::{argb,SidebarIcon};
            let divider=l.account_btn.top-scale(9,d);
            canvas.fill_round_rect(RECT{left:l.settings_btn.left,top:divider,right:l.settings_btn.right,bottom:divider+1},0.5,COL_BORDER_SUBTLE_ARGB);
            for (r,hit,label) in [
                (l.account_btn,HitId::AccountBtn,"Steam account"),
                (l.settings_btn,HitId::SettingsBtn,if self.busy_install {"Setting up…"} else if signed {"Sign out"} else {"Sign in"})
            ] {
                if !signed && hit==HitId::AccountBtn {continue;}
                if self.hovered==hit {
                    canvas.fill_round_rect(r,scale(7,d) as f32,crate::theme::COL_SURFACE_ALT_ARGB);
                }
                if hit==HitId::AccountBtn && self.avatar.is_some() {
                    let left=r.left+scale(9,d);
                    let top=(r.top+r.bottom)/2-scale(13,d);
                    if let Some(img)=&self.avatar {
                        canvas.draw_bitmap_rounded(img.hbitmap,RECT{left,top,right:left+scale(26,d),bottom:top+scale(26,d)},scale(13,d) as f32);
                    }
                } else {
                    canvas.sidebar_icon(r,if signed && hit==HitId::SettingsBtn {SidebarIcon::Exit} else {SidebarIcon::Steam},argb(255,220,228,235),d);
                }
                draw_text(hdc,self.fonts.small,label,RECT{left:r.left+scale(42,d),..r},COL_TEXT_PRIMARY,DT_LEFT|DT_VCENTER|DT_SINGLELINE);
            }
            return;
        }
        if signed {
            self.draw_secondary_button(
                hdc,
                canvas,
                l.account_btn,
                "Steam account",
                self.hovered == HitId::AccountBtn,
                self.pressed == HitId::AccountBtn,
                d,
            );
        }
        self.draw_secondary_button(
            hdc,
            canvas,
            l.settings_btn,
            if self.busy_install {
                "Setting up…"
            } else if signed {
                "Sign out"
            } else {
                "Sign in to Steam"
            },
            self.hovered == HitId::SettingsBtn,
            self.pressed == HitId::SettingsBtn,
            d,
        );
        // Bottom hairline divider
        canvas.fill_round_rect(
            RECT {
                left: 0,
                top: l.header_rect.bottom - 1,
                right: l.client_w,
                bottom: l.header_rect.bottom,
            },
            0.5,
            COL_BORDER_SUBTLE_ARGB,
        );
    }

    fn paint_input_card(&self, hdc: HDC, canvas: &GpCanvas, d: u32) {
        let l = &self.layout;
        canvas.fill_stroke_round_rect(
            l.input_card,
            scale(10, d) as f32,
            COL_SURFACE_ARGB,
            COL_BORDER_ARGB,
            1.0,
        );

        let lbl1 = RECT {
            left: l.url_box.left,
            top: l.url_box.top - scale(18, d),
            right: l.url_box.left + scale(240, d),
            bottom: l.url_box.top - scale(2, d),
        };
        draw_text(
            hdc,
            self.fonts.micro,
            "Add from Steam Workshop",
            lbl1,
            COL_TEXT_SECONDARY,
            DT_LEFT | DT_VCENTER | DT_SINGLELINE,
        );
        canvas.fill_stroke_round_rect(
            l.url_box,
            scale(7, d) as f32,
            COL_INPUT_BG_ARGB,
            if self.fetching_meta {
                COL_BORDER_FOCUS_ARGB
            } else {
                COL_BORDER_ARGB
            },
            1.0,
        );
        self.draw_secondary_button(
            hdc,
            canvas,
            l.paste_btn,
            "Paste",
            self.hovered == HitId::PasteBtn,
            self.pressed == HitId::PasteBtn,
            d,
        );
        self.draw_secondary_button(
            hdc,
            canvas,
            l.fetch_btn,
            if self.fetching_meta { "…" } else { "Preview" },
            self.hovered == HitId::FetchBtn,
            self.pressed == HitId::FetchBtn,
            d,
        );

        // Download / Cancel primary button
        let is_busy = self.busy_download || self.busy_install;
        let btn_bg = if is_busy {
            if self.hovered == HitId::DownloadBtn {
                COL_DANGER_HOVER_ARGB
            } else {
                COL_DANGER_ARGB
            }
        } else if self.pressed == HitId::DownloadBtn {
            COL_ACCENT_PRESSED_ARGB
        } else if self.hovered == HitId::DownloadBtn {
            COL_ACCENT_HOVER_ARGB
        } else {
            COL_ACCENT_ARGB
        };
        canvas.fill_round_rect(l.download_btn, scale(8, d) as f32, btn_bg);
        draw_text(
            hdc,
            self.fonts.body_semi,
            if is_busy {
                "Cancel"
            } else {
                if matches!(&self.preview,PreviewSource::Remote(m) if self.library.iter().any(|e|e.matches_item(&m.item_id,&m.title,m.file_size)))
                {
                    "Use saved item"
                } else {
                    "Download wallpaper"
                }
            },
            l.download_btn,
            COL_TEXT_WHITE,
            DT_CENTER | DT_VCENTER | DT_SINGLELINE,
        );

        // Progress bar
        let pb = l.progress_bar;
        let pr = scale(4, d) as f32;
        if is_busy {
            canvas.fill_round_rect(pb, pr, COL_INPUT_BG_ARGB);
        }
        if self.progress_indeterminate && is_busy {
            let track_w = (pb.right - pb.left).max(1);
            let seg_w = (track_w / 3).max(scale(44, d)).min(track_w);
            let travel = (track_w - seg_w).max(0) as f32;
            // Smooth ping-pong phase
            let p = if self.progress_phase < 0.5 {
                self.progress_phase * 2.0
            } else {
                (1.0 - self.progress_phase) * 2.0
            };
            let x0 = pb.left + (travel * p) as i32;
            let fill_rect = RECT {
                left: x0,
                top: pb.top,
                right: (x0 + seg_w).min(pb.right),
                bottom: pb.bottom,
            };
            canvas.fill_round_rect(fill_rect, pr, COL_ACCENT_ARGB);
        } else {
            let fill_w =
                ((pb.right - pb.left) as f32 * self.progress_fraction.clamp(0.0, 1.0)) as i32;
            if fill_w > 2 {
                let fill_col = match self.status_tone {
                    StatusTone::Success => COL_SUCCESS_ARGB,
                    StatusTone::Error => COL_DANGER_ARGB,
                    StatusTone::Warning => COL_WARNING_ARGB,
                    _ => COL_ACCENT_ARGB,
                };
                let fill_rect = RECT {
                    left: pb.left,
                    top: pb.top,
                    right: (pb.left + fill_w).min(pb.right),
                    bottom: pb.bottom,
                };
                canvas.fill_round_rect(fill_rect, pr, fill_col);
            }
        }

        // Status text underneath progress bar
        let st_color = match self.status_tone {
            StatusTone::Neutral => COL_TEXT_SECONDARY,
            StatusTone::Info => COL_ACCENT_TEXT,
            StatusTone::Success => COL_SUCCESS,
            StatusTone::Warning => COL_WARNING,
            StatusTone::Error => COL_DANGER,
        };
        let st_rect = RECT {
            left: pb.left,
            top: if is_busy {
                pb.bottom + scale(4, d)
            } else {
                l.download_btn.top
            },
            right: pb.right,
            bottom: l.download_btn.bottom,
        };
        draw_text(
            hdc,
            self.fonts.small,
            if matches!(self.status_tone, StatusTone::Neutral) {
                "Paste a link to preview a wallpaper."
            } else {
                &self.status_text
            },
            st_rect,
            st_color,
            DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX,
        );

        // Log toggle link
        let log_label = if self.log_open {
            "Hide Log ▴"
        } else {
            "Show Log ▾"
        };
        let log_col = if self.hovered == HitId::ToggleLogBtn {
            COL_TEXT_PRIMARY
        } else {
            COL_TEXT_SECONDARY
        };
        draw_text(
            hdc,
            self.fonts.small_semi,
            log_label,
            l.toggle_log_btn,
            log_col,
            windows_sys::Win32::Graphics::Gdi::DT_RIGHT | DT_VCENTER | DT_SINGLELINE,
        );
    }

    fn paint_preview_card(&self, hdc: HDC, canvas: &GpCanvas, d: u32) {
        let l = &self.layout;
        canvas.fill_stroke_round_rect(
            l.preview_card,
            scale(10, d) as f32,
            COL_SURFACE_ARGB,
            COL_BORDER_ARGB,
            1.0,
        );

        let cached=if let PreviewSource::Local(entry)=&self.preview {
            let th=l.lib_row_h-scale(14,d);
            entry.artwork().and_then(|path|self.thumb_cache.get(&format!("{}|{}x{}",path.display(),th*16/9,th)))
        }else{None};
        if let Some(bmp) = self.preview_thumb.as_ref().map(|b|b.hbitmap).or(cached) {
            canvas.draw_bitmap_rounded(bmp, l.preview_thumb, scale(8, d) as f32);
            canvas.stroke_round_rect(l.preview_thumb, scale(8, d) as f32, COL_BORDER_ARGB, 1.0);
        } else {
            let ph_label = match &self.preview {
                PreviewSource::None => "No preview loaded",
                _ => "No thumbnail",
            };
            draw_placeholder_thumb(hdc, canvas, l.preview_thumb, d, ph_label, self.fonts.small);
        }

        if self.has_preview_actions() && !matches!(&self.preview,PreviewSource::Local(e) if e.artwork().is_none()) {
            let r=RECT {left:l.preview_thumb.left+scale(8,d),top:l.preview_thumb.bottom-scale(31,d),right:l.preview_thumb.left+scale(98,d),bottom:l.preview_thumb.bottom-scale(8,d)};
            canvas.fill_round_rect(r,5.,crate::theme::argb(225,15,16,17));
            draw_text(hdc,self.fonts.small,"▶  Preview",r,COL_TEXT_PRIMARY,DT_CENTER|DT_VCENTER|DT_SINGLELINE);
        }
        let info_x = l.preview_thumb.right + scale(16, d);
        let info_r = l.preview_card.right - scale(14, d);

        match &self.preview {
            PreviewSource::None => {
                draw_text(
                    hdc,
                    self.fonts.heading,
                    "Preview a wallpaper",
                    RECT {
                        left: info_x,
                        top: l.preview_thumb.top + scale(22, d),
                        right: info_r,
                        bottom: l.preview_thumb.top + scale(46, d),
                    },
                    COL_TEXT_PRIMARY,
                    DT_LEFT | DT_SINGLELINE | DT_END_ELLIPSIS,
                );
                draw_text(
                    hdc,
                    self.fonts.small,
                    "Paste a Workshop link above, or select a wallpaper from your library.",
                    RECT {
                        left: info_x,
                        top: l.preview_thumb.top + scale(52, d),
                        right: info_r,
                        bottom: l.preview_thumb.bottom,
                    },
                    COL_TEXT_MUTED,
                    DT_LEFT | DT_WORDBREAK | DT_NOPREFIX,
                );
            }
            PreviewSource::Remote(meta) => {
                let local_entry = self.preview_local_entry();
                let (primary, has_folder) = match local_entry {
                    Some(e) if e.is_from_cache => {
                        (("Move to Folder", Some("SteamCMD Cache")), true)
                    }
                    Some(e) if e.playable() && e.main_file.is_some() => {
                        (("Apply wallpaper", Some("In Local Files")), true)
                    }
                    Some(_) => (("Open folder", Some("In Local Files")), true),
                    None => (("Open on Steam", None), false),
                };
                self.paint_preview_details(
                    hdc,
                    canvas,
                    d,
                    info_x,
                    info_r,
                    &meta.title,
                    &meta.item_id,
                    &format!("App {}", meta.app_id),
                    if meta.file_size > 0 {
                        Some(format_bytes(meta.file_size))
                    } else {
                        None
                    },
                    meta.tags.first().map(String::as_str),
                    &meta.description,
                    primary,
                    has_folder,
                );
            }
            PreviewSource::Local(entry) => {
                let primary_lbl = if !entry.playable() {
                    "Open folder"
                } else if entry.is_from_cache {
                    "Move to Folder"
                } else {
                    "Apply wallpaper"
                };
                let status_pill = if entry.is_from_cache {
                    Some("SteamCMD Cache")
                } else {
                    Some(if entry.loose { "Local file" } else { "Downloaded" })
                };
                let type_badge = match entry.wallpaper_type.to_ascii_lowercase().as_str() {
                    "scene" => "SCENE · EXPERIMENTAL".to_string(),
                    "web" => "WEB · EXPERIMENTAL".to_string(),
                    _ => entry.wallpaper_type.to_ascii_uppercase(),
                };
                self.paint_preview_details(
                    hdc,
                    canvas,
                    d,
                    info_x,
                    info_r,
                    &entry.title,
                    &entry.item_id,
                    &type_badge,
                    Some(format_bytes(entry.size_bytes)),
                    entry.tags.first().map(String::as_str),
                    match entry.wallpaper_type.to_ascii_lowercase().as_str() {
                        "web" => "Renders a silent loop from local HTML. Apply only projects you trust. Live interaction is unavailable.",
                        "scene" => "Renders a silent loop from supported 2D layers. Some effects require Wallpaper Engine assets.",
                        _ => &entry.description,
                    },
                    (primary_lbl, status_pill),
                    true,
                );
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn paint_preview_details(
        &self,
        hdc: HDC,
        canvas: &GpCanvas,
        d: u32,
        info_x: i32,
        info_r: i32,
        title: &str,
        item_id: &str,
        type_label: &str,
        size_label: Option<String>,
        tag: Option<&str>,
        desc: &str,
        (primary_label, state_badge): (&str, Option<&str>),
        has_local_folder: bool,
    ) {
        let l = &self.layout;
        let top = l.preview_thumb.top;
        // Title (up to 2 lines)
        let mut calc = RECT {
            left: info_x,
            top,
            right: info_r,
            bottom: top + scale(44, d),
        };
        draw_text(
            hdc,
            self.fonts.heading,
            title,
            calc,
            COL_TEXT_PRIMARY,
            DT_LEFT | DT_WORDBREAK | DT_END_ELLIPSIS | DT_NOPREFIX,
        );
        // Check approximate title height
        let mut measure = calc;
        let wide: Vec<u16> = title.encode_utf16().collect();
        unsafe {
            let old = SelectObject(hdc, self.fonts.heading as _);
            windows_sys::Win32::Graphics::Gdi::DrawTextW(
                hdc,
                wide.as_ptr(),
                wide.len() as i32,
                &mut measure,
                DT_CALCRECT | DT_WORDBREAK | DT_NOPREFIX,
            );
            SelectObject(hdc, old);
        }
        let title_h = (measure.bottom - measure.top)
            .min(scale(42, d))
            .max(scale(22, d));
        let badge_y = top + title_h + scale(6, d);
        let mut bx = info_x;

        if let Some(sb) = state_badge {
            let col = if sb == "SteamCMD Cache" {
                (COL_WARNING_BG_ARGB, COL_WARNING)
            } else {
                (COL_SUCCESS_BG_ARGB, COL_SUCCESS)
            };
            bx = self.draw_chip(hdc, canvas, bx, badge_y, sb, col.0, col.1, d);
        }
        if !item_id.is_empty() {
            let id_txt = format!("ID {item_id}");
            bx = self.draw_chip(
                hdc,
                canvas,
                bx,
                badge_y,
                &id_txt,
                COL_ACCENT_SOFT_ARGB,
                COL_ACCENT_TEXT,
                d,
            );
        }
        bx = self.draw_chip(
            hdc,
            canvas,
            bx,
            badge_y,
            type_label,
            COL_SURFACE_ALT_ARGB,
            COL_TEXT_SECONDARY,
            d,
        );
        if let Some(sz) = size_label {
            bx = self.draw_chip(
                hdc,
                canvas,
                bx,
                badge_y,
                &sz,
                COL_SURFACE_ALT_ARGB,
                COL_TEXT_SECONDARY,
                d,
            );
        }
        if let Some(tg) = tag {
            if bx + scale(60, d) < info_r {
                let _ = self.draw_chip(
                    hdc,
                    canvas,
                    bx,
                    badge_y,
                    tg,
                    COL_SURFACE_ALT_ARGB,
                    COL_TEXT_MUTED,
                    d,
                );
            }
        }

        let desc_top = badge_y + scale(26, d);
        let desc_bottom = l.preview_open_btn.top - scale(8, d);
        if desc_bottom > desc_top + scale(14, d) && !desc.is_empty() {
            calc = RECT {
                left: info_x,
                top: desc_top,
                right: info_r,
                bottom: desc_bottom,
            };
            draw_text(
                hdc,
                self.fonts.small,
                desc,
                calc,
                COL_TEXT_MUTED,
                DT_LEFT | DT_WORDBREAK | DT_END_ELLIPSIS | DT_NOPREFIX | 0x2000, /* DT_EDITCONTROL */
            );
        }

        self.draw_secondary_button(
            hdc,
            canvas,
            l.preview_open_btn,
            primary_label,
            self.hovered == HitId::PreviewOpenBtn,
            self.pressed == HitId::PreviewOpenBtn,
            d,
        );
        if has_local_folder {
            self.draw_secondary_button(
                hdc,
                canvas,
                l.preview_folder_btn,
                "Open folder",
                self.hovered == HitId::PreviewFolderBtn,
                self.pressed == HitId::PreviewFolderBtn,
                d,
            );
        }
        let copy_btn_rect = if has_local_folder {
            l.preview_copy_id_btn
        } else {
            l.preview_folder_btn
        };
        if !item_id.is_empty() {
            self.draw_secondary_button(
                hdc,
                canvas,
                copy_btn_rect,
                "Copy ID",
                self.hovered == HitId::PreviewCopyIdBtn,
                self.pressed == HitId::PreviewCopyIdBtn,
                d,
            );
        }
    }

    fn paint_library_card(&mut self, hdc: HDC, canvas: &GpCanvas, d: u32) {
        let lib_card = self.layout.lib_card;
        let lib_header = self.layout.lib_header;
        let lib_refresh_btn = self.layout.lib_refresh_btn;
        let lib_viewport = self.layout.lib_viewport;
        let lib_row_h = self.layout.lib_row_h;

        canvas.fill_stroke_round_rect(
            lib_card,
            scale(10, d) as f32,
            COL_SURFACE_ARGB,
            COL_BORDER_ARGB,
            1.0,
        );

        let (select_all_r, clear_sel_r, bulk_del_r) = self.lib_header_buttons();
        let leftmost_btn_x = bulk_del_r
            .or(clear_sel_r)
            .or(select_all_r)
            .map(|r| r.left)
            .unwrap_or(self.layout.open_out_btn.left);
        let header_text_rect = RECT {
            right: (leftmost_btn_x - scale(10, d)).max(lib_header.left + scale(40, d)),
            ..lib_header
        };
        let sel_count = self.lib_selection.len();
        let header_lbl = if sel_count > 0 {
            let sel_bytes = self.lib_selection.total_selected_bytes(&self.library);
            format!(
                "My wallpapers   ·   {}   ·   {} selected ({})",
                self.library.len(),
                sel_count,
                format_bytes(sel_bytes)
            )
        } else {
            format!("My wallpapers   ·   {}", self.library.len())
        };
        draw_text(
            hdc,
            self.fonts.body_semi,
            &header_lbl,
            header_text_rect,
            if sel_count > 0 {
                COL_ACCENT_TEXT
            } else {
                COL_TEXT_SECONDARY
            },
            DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX,
        );
        if let Some(r) = bulk_del_r {
            let lbl = format!("Delete ({sel_count})");
            self.draw_danger_subtle_button(
                hdc,
                canvas,
                r,
                &lbl,
                self.hovered == HitId::LibBulkDeleteBtn,
                d,
            );
        }
        if let Some(r) = clear_sel_r {
            self.draw_secondary_button(
                hdc,
                canvas,
                r,
                "Clear",
                self.hovered == HitId::LibClearSelBtn,
                self.pressed == HitId::LibClearSelBtn,
                d,
            );
        }
        if let Some(r) = select_all_r {
            self.draw_secondary_button(
                hdc,
                canvas,
                r,
                "Select all",
                self.hovered == HitId::LibSelectAllBtn,
                self.pressed == HitId::LibSelectAllBtn,
                d,
            );
        }
        self.draw_secondary_button(
            hdc,
            canvas,
            lib_refresh_btn,
            "Refresh",
            self.hovered == HitId::RefreshLibBtn,
            self.pressed == HitId::RefreshLibBtn,
            d,
        );

        self.draw_secondary_button(
            hdc,
            canvas,
            self.layout.open_out_btn,
            "Open folder",
            self.hovered == HitId::OpenOutBtn,
            self.pressed == HitId::OpenOutBtn,
            d,
        );
        if self.library.is_empty() {
            draw_text(
                hdc,
                self.fonts.body,
                "Add media to the wallpapers folder and click Refresh.\nYou can also download a project from Workshop.",
                lib_viewport,
                COL_TEXT_MUTED,
                DT_CENTER | DT_VCENTER | DT_WORDBREAK,
            );
            return;
        }

        // Clip drawing to viewport
        unsafe {
            windows_sys::Win32::Graphics::Gdi::IntersectClipRect(
                hdc,
                lib_viewport.left,
                lib_viewport.top,
                lib_viewport.right,
                lib_viewport.bottom,
            );
        }

        let thumb_h = lib_row_h - scale(14, d);
        let thumb_w = (thumb_h * 16) / 9;

        // Pre-queue visible row thumbnails
        let mut visible_entries: Vec<(usize, WallpaperEntry)> = Vec::new();
        for (idx, entry) in self.library.iter().enumerate() {
            let (row, _, _, _, _) = self.row_rects(idx);
            if row.bottom < lib_viewport.top || row.top > lib_viewport.bottom {
                continue;
            }
            visible_entries.push((idx, entry.clone()));
        }

        for (_idx, entry) in &visible_entries {
            self.ensure_row_thumb(entry, thumb_w, thumb_h);
        }

        for (idx, entry) in visible_entries {
            let (row, _check_r, action_r, folder_r, del_r) = self.row_rects(idx);
            let checked = self.lib_selection.is_selected(idx);
            let selected = self.selected_lib_idx == Some(idx);
            let hovered_check = self.hovered == HitId::LibRowCheck(idx);
            let hovered_row = matches!(
                self.hovered,
                HitId::LibRow(i)
                    | HitId::LibRowCheck(i)
                    | HitId::LibRowAction(i)
                    | HitId::LibRowFolder(i)
                    | HitId::LibRowDelete(i) if i == idx
            );

            let bg = if checked {
                COL_ACCENT_SOFT_ARGB
            } else if selected {
                COL_SURFACE_SELECTED_ARGB
            } else if hovered_row {
                COL_SURFACE_HOVER_ARGB
            } else {
                COL_SURFACE_ALT_ARGB
            };
            let border = if checked || selected {
                COL_BORDER_FOCUS_ARGB
            } else {
                COL_BORDER_SUBTLE_ARGB
            };
            canvas.fill_stroke_round_rect(row, scale(8, d) as f32, bg, border, 1.0);

            // Row multi-select checkbox
            let cb_sz = scale(18, d);
            let cb_x = row.left + scale(11, d);
            let cb_y = row.top + ((row.bottom - row.top) - cb_sz) / 2;
            let cb_rect = RECT {
                left: cb_x,
                top: cb_y,
                right: cb_x + cb_sz,
                bottom: cb_y + cb_sz,
            };
            let cb_bg = if checked {
                if hovered_check {
                    COL_ACCENT_HOVER_ARGB
                } else {
                    COL_ACCENT_ARGB
                }
            } else if hovered_check {
                COL_SURFACE_HOVER_ARGB
            } else {
                COL_INPUT_BG_ARGB
            };
            let cb_border = if checked || hovered_check {
                COL_BORDER_FOCUS_ARGB
            } else {
                COL_BORDER_ARGB
            };
            canvas.fill_stroke_round_rect(cb_rect, scale(4, d) as f32, cb_bg, cb_border, 1.2);
            if checked {
                canvas.draw_checkmark(
                    cb_rect,
                    0xFFFFFFFF,
                    (scale(2, d) as f32).max(1.8),
                );
            }

            let t_rect = RECT {
                left: row.left + scale(38, d),
                top: row.top + scale(7, d),
                right: row.left + scale(38, d) + thumb_w,
                bottom: row.top + scale(7, d) + thumb_h,
            };
            if let Some(path) = entry.artwork() {
                let key = format!("{}|{}x{}", path.display(), thumb_w, thumb_h);
                if let Some(hbmp) = self.thumb_cache.get(&key) {
                    canvas.draw_bitmap_rounded(hbmp, t_rect, scale(6, d) as f32);
                } else {
                    draw_placeholder_thumb(hdc, canvas, t_rect, d, if self.failed_art.contains(&key) {"Media"}else{"…"}, self.fonts.micro);
                }
            } else {
                draw_placeholder_thumb(hdc, canvas, t_rect, d, &entry.wallpaper_type.to_uppercase(), self.fonts.micro);
            }

            let tx = t_rect.right + scale(12, d);
            let tr = action_r.left - scale(10, d);
            draw_text(
                hdc,
                self.fonts.body_semi,
                &entry.title,
                RECT {
                    left: tx,
                    top: row.top + scale(15, d),
                    right: tr,
                    bottom: row.top + scale(36, d),
                },
                COL_TEXT_PRIMARY,
                DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX,
            );

            let type_text = match entry.wallpaper_type.to_ascii_lowercase().as_str() {
                "scene" => "SCENE (EXP)".to_string(),
                "web" => "WEB (EXP)".to_string(),
                _ => entry.wallpaper_type.to_ascii_uppercase(),
            };
            let mut meta_line = format!(
                "{}  •  {}",
                type_text,
                format_bytes(entry.size_bytes)
            );
            if let Some(tag) = entry.tags.first() {
                meta_line.push_str(&format!("  ·  {}", tag));
            }
            if entry.is_from_cache {
                meta_line.push_str("  •  SteamCMD cache");
            }
            draw_text(
                hdc,
                self.fonts.small,
                &meta_line,
                RECT {
                    left: tx,
                    top: row.top + scale(38, d),
                    right: tr,
                    bottom: row.top + scale(59, d),
                },
                if entry.is_from_cache {
                    COL_WARNING
                } else {
                    COL_TEXT_SECONDARY
                },
                DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX,
            );
            let act_lbl = if !entry.playable() {
                "Files"
            } else if entry.is_from_cache {
                "Move"
            } else {
                "Apply"
            };
            self.draw_secondary_button(
                hdc,
                canvas,
                action_r,
                act_lbl,
                self.hovered == HitId::LibRowAction(idx),
                self.pressed == HitId::LibRowAction(idx),
                d,
            );
            self.draw_secondary_button(
                hdc,
                canvas,
                folder_r,
                "Folder",
                self.hovered == HitId::LibRowFolder(idx),
                self.pressed == HitId::LibRowFolder(idx),
                d,
            );
            self.draw_danger_subtle_button(
                hdc,
                canvas,
                del_r,
                "Delete",
                self.hovered == HitId::LibRowDelete(idx),
                d,
            );
        }

        // Remove clip
        unsafe {
            windows_sys::Win32::Graphics::Gdi::SelectClipRgn(hdc, null_mut());
        }
    }

    fn paint_log_panel(&self, hdc: HDC, canvas: &GpCanvas, d: u32) {
        let l = &self.layout;
        canvas.fill_stroke_round_rect(
            l.log_panel,
            scale(8, d) as f32,
            COL_INPUT_BG_ARGB,
            COL_BORDER_ARGB,
            1.0,
        );
        draw_text(
            hdc,
            self.fonts.micro,
            "ACTIVITY LOG (STEAMCMD OUTPUT)",
            RECT {
                left: l.log_panel.left + scale(10, d),
                top: l.log_panel.top + scale(4, d),
                right: l.log_copy_btn.left - scale(8, d),
                bottom: l.log_panel.top + scale(24, d),
            },
            COL_TEXT_MUTED,
            DT_LEFT | DT_VCENTER | DT_SINGLELINE,
        );
        self.draw_secondary_button(
            hdc,
            canvas,
            l.log_copy_btn,
            "Copy",
            self.hovered == HitId::LogCopyBtn,
            self.pressed == HitId::LogCopyBtn,
            d,
        );
        self.draw_secondary_button(
            hdc,
            canvas,
            l.log_clear_btn,
            "Clear",
            self.hovered == HitId::LogClearBtn,
            self.pressed == HitId::LogClearBtn,
            d,
        );
    }

    fn draw_secondary_button(
        &self,
        hdc: HDC,
        canvas: &GpCanvas,
        rect: RECT,
        label: &str,
        hovered: bool,
        pressed: bool,
        d: u32,
    ) {
        let bg = if pressed {
            COL_SURFACE_SELECTED_ARGB
        } else if hovered {
            COL_SURFACE_HOVER_ARGB
        } else {
            COL_SURFACE_ALT_ARGB
        };
        let border = if hovered {
            COL_BORDER_FOCUS_ARGB
        } else {
            COL_BORDER_ARGB
        };
        canvas.fill_stroke_round_rect(rect, scale(6, d) as f32, bg, border, 1.0);
        draw_text(
            hdc,
            self.fonts.small_semi,
            label,
            rect,
            COL_TEXT_PRIMARY,
            DT_CENTER | DT_VCENTER | DT_SINGLELINE,
        );
    }

    fn draw_danger_subtle_button(
        &self,
        hdc: HDC,
        canvas: &GpCanvas,
        rect: RECT,
        label: &str,
        hovered: bool,
        d: u32,
    ) {
        let bg = if hovered {
            COL_DANGER_ARGB
        } else {
            COL_DANGER_BG_ARGB
        };
        let txt = if hovered { COL_TEXT_WHITE } else { COL_DANGER };
        canvas.fill_stroke_round_rect(rect, scale(6, d) as f32, bg, COL_DANGER_BG_ARGB, 1.0);
        draw_text(
            hdc,
            self.fonts.small_semi,
            label,
            rect,
            txt,
            DT_CENTER | DT_VCENTER | DT_SINGLELINE,
        );
    }

    fn draw_chip(
        &self,
        hdc: HDC,
        canvas: &GpCanvas,
        x: i32,
        y: i32,
        label: &str,
        bg: u32,
        fg: COLORREF,
        d: u32,
    ) -> i32 {
        let tw = measure_text_width(hdc, self.fonts.micro, label);
        let w = tw + scale(14, d);
        let h = scale(20, d);
        let r = RECT {
            left: x,
            top: y,
            right: x + w,
            bottom: y + h,
        };
        canvas.fill_round_rect(r, scale(5, d) as f32, bg);
        draw_text(
            hdc,
            self.fonts.micro,
            label,
            r,
            fg,
            DT_CENTER | DT_VCENTER | DT_SINGLELINE,
        );
        r.right + scale(6, d)
    }
}

use crate::signin::{Login, Step};
#[derive(PartialEq, Clone, Copy)]
enum Form {
    Account,
    Password,
    Guard,
    Waiting,
    Approve,
}
struct SettingsState {
    main_hwnd: HWND,
    dpi: u32,
    fonts: FontSet,
    bg_brush: HBRUSH,
    input_brush: HBRUSH,
    user_edit: HWND,
    secret: HWND,
    submit: HWND,
    form: Form,
    error: Option<&'static str>,
    session: Option<Login>,
    complete: bool,
}
impl SettingsState {
    unsafe fn change(&mut self, h: HWND, f: Form, err: Option<&'static str>) {
        self.form = f;
        self.error = err;
        let account = f == Form::Account;
        let waiting = matches!(f, Form::Waiting | Form::Approve);
        SetWindowTextW(self.secret, to_wide("").as_ptr());
        SendMessageW(self.secret, 0xcd, 0, 0);
        ShowWindow(self.user_edit, if account { SW_SHOW } else { SW_HIDE });
        ShowWindow(
            self.secret,
            if account || waiting { SW_HIDE } else { SW_SHOW },
        );
        EnableWindow(self.submit, (!waiting) as i32);
        SetWindowTextW(self.submit, to_wide(self.label()).as_ptr());
        SetFocus(if account {
            self.user_edit
        } else if waiting {
            windows_sys::Win32::UI::WindowsAndMessaging::GetDlgItem(h, IDS_CANCEL as i32)
        } else {
            self.secret
        });
        InvalidateRect(h, null(), 1);
        InvalidateRect(self.submit, null(), 1);
    }
    fn label(&self) -> &'static str {
        match self.form {
            Form::Account => "Continue",
            Form::Password => "Sign in",
            Form::Guard => "Verify",
            _ => "Waiting…",
        }
    }
    unsafe fn fail(&mut self, h: HWND, msg: &'static str) {
        self.session = None;
        windows_sys::Win32::UI::WindowsAndMessaging::KillTimer(h, 3);
        self.change(h, Form::Account, Some(msg));
    }
    unsafe fn advance(&mut self, h: HWND) {
        match self.form {
            Form::Account => {
                let name = get_window_text(self.user_edit);
                if !crate::signin::valid_user(name.trim()) {
                    self.change(
                        h,
                        Form::Account,
                        Some("Enter your Steam account name, not a profile URL."),
                    );
                    return;
                }
                let main = &*(GetWindowLongPtrW(self.main_hwnd, GWLP_USERDATA) as *const AppState);
                let Some(exe) = main.steamcmd_path.as_ref() else {
                    return;
                };
                match Login::start(exe, name.trim()) {
                    Ok(s) => {
                        self.session = Some(s);
                        self.change(h, Form::Waiting, None);
                        windows_sys::Win32::UI::WindowsAndMessaging::SetTimer(h, 3, 150, None);
                    }
                    Err(_) => self.fail(h, "Couldn't start Steam. Check the Steam installation."),
                }
            }
            Form::Password | Form::Guard => {
                let mut buf = [0u16; 257];
                let n = GetWindowTextW(self.secret, buf.as_mut_ptr(), 257) as usize;
                if n == 0 {
                    return;
                }
                let mut value = String::from_utf16(&buf[..n]).unwrap_or_default();
                for x in &mut buf {
                    std::ptr::write_volatile(x, 0)
                }
                let ok = self
                    .session
                    .as_mut()
                    .is_some_and(|s| s.submit(&value).is_ok());
                for x in value.as_bytes_mut() {
                    std::ptr::write_volatile(x, 0)
                }
                if ok {
                    self.change(h, Form::Waiting, None)
                } else {
                    self.fail(h, "Steam couldn't read that input. Please try again.")
                }
            }
            _ => {}
        }
    }
    unsafe fn paint(&self, h: HWND) {
        let mut ps: PAINTSTRUCT = std::mem::zeroed();
        let dc = BeginPaint(h, &mut ps);
        let d = self.dpi;
        let rect = |x, y, r, b| RECT {
            left: scale(x, d),
            top: scale(y, d),
            right: scale(r, d),
            bottom: scale(b, d),
        };
        FillRect(dc, &ps.rcPaint, self.bg_brush);
        let (title,field,help)=match self.form{
 Form::Account=>("Sign in to Steam","Account name","Use your Steam login name to download wallpapers. Browsing is available without an account."),
 Form::Password=>("Sign in to Steam","Password","Luma sends your password to SteamCMD on this PC. Steam may remember your session."),
 Form::Guard=>("Steam Guard","Verification code","Enter the code from Steam Guard or your email."),
 Form::Waiting=>("Connecting to Steam","Waiting for Steam…","Keep this window open while Steam checks your account."),
 Form::Approve=>("Steam Guard","Check your phone","Approve the sign-in request in the Steam mobile app. This window closes when Steam confirms.")
 };
        let flags = DT_SINGLELINE | DT_LEFT | DT_VCENTER | DT_NOPREFIX;
        draw_text(
            dc,
            self.fonts.title,
            title,
            rect(28, 22, 418, 55),
            COL_TEXT_PRIMARY,
            flags,
        );
        draw_text(
            dc,
            self.fonts.body,
            help,
            rect(28, 63, 414, 116),
            COL_TEXT_SECONDARY,
            DT_LEFT | DT_WORDBREAK | DT_NOPREFIX,
        );
        draw_text(
            dc,
            self.fonts.small_semi,
            field,
            rect(28, 118, 414, 143),
            COL_TEXT_PRIMARY,
            flags,
        );
        if !matches!(self.form, Form::Waiting | Form::Approve) {
            if let Some(c) = GpCanvas::from_hdc(dc) {
                c.fill_stroke_round_rect(
                    rect(28, 149, 414, 193),
                    7.0,
                    COL_INPUT_BG_ARGB,
                    COL_BORDER_FOCUS_ARGB,
                    1.0,
                );
            }
        }
        if let Some(e) = self.error {
            draw_text(
                dc,
                self.fonts.small,
                e,
                rect(28, 201, 416, 243),
                COL_DANGER,
                DT_WORDBREAK | DT_LEFT,
            );
        }
        EndPaint(h, &ps);
    }
}
unsafe extern "system" fn settings_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        BS_OWNERDRAW, ES_PASSWORD, WM_DRAWITEM, WM_TIMER,
    };
    if msg == WM_CREATE {
        enable_dark_titlebar(hwnd);
        let cs = &*(lparam as *const CREATESTRUCTW);
        let main = &*(cs.lpCreateParams as *const AppState);
        let dpi = main.dpi;
        let fonts = FontSet::new(dpi);
        let ctrl = |cls: &str, text: &str, style: u32, id: usize, x, y, w, h| {
            let a = CreateWindowExW(
                0,
                to_wide(cls).as_ptr(),
                to_wide(text).as_ptr(),
                WS_CHILD | WS_TABSTOP | style,
                scale(x, dpi),
                scale(y, dpi),
                scale(w, dpi),
                scale(h, dpi),
                hwnd,
                id as _,
                GetModuleHandleW(null()),
                null_mut(),
            );
            SendMessageW(a, 0x30, fonts.body as usize, 1);
            a
        };
        let user_edit = ctrl(
            "EDIT",
            main.cached_account.as_deref().unwrap_or(""),
            WS_VISIBLE | ES_AUTOHSCROLL as u32,
            IDS_USER_EDIT,
            40,
            161,
            362,
            23,
        );
        let secret = ctrl(
            "EDIT",
            "",
            (ES_AUTOHSCROLL | ES_PASSWORD) as u32,
            213,
            40,
            161,
            362,
            23,
        );
        SendMessageW(user_edit, 0xc5, 64, 0);
        SendMessageW(secret, 0xc5, 256, 0);
        let submit = ctrl(
            "BUTTON",
            "Continue",
            WS_VISIBLE | BS_OWNERDRAW as u32,
            IDS_SIGN_IN,
            244,
            246,
            170,
            40,
        );
        ctrl(
            "BUTTON",
            "Cancel",
            WS_VISIBLE | BS_OWNERDRAW as u32,
            IDS_CANCEL,
            28,
            246,
            104,
            40,
        );
        let st = Box::new(SettingsState {
            main_hwnd: main.hwnd,
            dpi,
            fonts,
            bg_brush: CreateSolidBrush(COL_BG),
            input_brush: CreateSolidBrush(COL_INPUT_BG),
            user_edit,
            secret,
            submit,
            form: Form::Account,
            error: None,
            session: None,
            complete: false,
        });
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, Box::into_raw(st) as isize);
        SetFocus(user_edit);
        return 0;
    }
    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut SettingsState;
    if ptr.is_null() {
        return DefWindowProcW(hwnd, msg, wparam, lparam);
    }
    let st = &mut *ptr;
    match msg {
        WM_ERASEBKGND => 1,
        WM_PAINT => {
            st.paint(hwnd);
            0
        }
        WM_DRAWITEM => {
            let item = &*(lparam as *const windows_sys::Win32::UI::Controls::DRAWITEMSTRUCT);
            let main = item.CtlID as usize == IDS_SIGN_IN;
            FillRect(item.hDC, &item.rcItem, st.bg_brush);
            let waiting = matches!(st.form, Form::Waiting | Form::Approve);
            if let Some(c) = GpCanvas::from_hdc(item.hDC) {
                c.fill_round_rect(
                    item.rcItem,
                    7.,
                    if item.itemState & 1 != 0 {
                        COL_ACCENT_PRESSED_ARGB
                    } else if main && !waiting {
                        COL_ACCENT_ARGB
                    } else {
                        COL_SURFACE_ALT_ARGB
                    },
                );
                if item.itemState & 16 != 0 {
                    c.stroke_round_rect(item.rcItem, 7., COL_BORDER_FOCUS_ARGB, 2.);
                }
            }
            draw_text(
                item.hDC,
                st.fonts.body_semi,
                if main { st.label() } else { "Cancel" },
                item.rcItem,
                if main && waiting {
                    COL_TEXT_MUTED
                } else {
                    COL_TEXT_WHITE
                },
                DT_CENTER | DT_VCENTER | DT_SINGLELINE,
            );
            1
        }
        WM_CTLCOLOREDIT => {
            SetTextColor(wparam as _, COL_TEXT_PRIMARY);
            SetBkColor(wparam as _, COL_INPUT_BG);
            st.input_brush as _
        }
        WM_TIMER if wparam == 3 => {
            match st.session.as_mut().and_then(Login::poll) {
                Some(Step::Password) => st.change(hwnd, Form::Password, None),
                Some(Step::Guard) => st.change(hwnd, Form::Guard, None),
                Some(Step::Approve) if st.form == Form::Waiting => {
                    st.change(hwnd, Form::Approve, None)
                }
                Some(Step::Failed(e)) => st.fail(hwnd, e),
                Some(Step::Done) => {
                    let main =
                        &mut *(GetWindowLongPtrW(st.main_hwnd, GWLP_USERDATA) as *mut AppState);
                    let user = st.session.as_ref().unwrap().user.clone();
                    main.avatar=crate::avatar::load(Some(&user));
                    main.cached_account = Some(user);
                    main.recompute_layout();
                    main.set_status("Signed in to Steam.", StatusTone::Success);
                    st.complete = true;
                    let parent = st.main_hwnd;
                    DestroyWindow(hwnd);
                    PostMessageW(parent, WM_SIGNED_IN, 0, 0);
                }
                _ => {}
            }
            0
        }
        WM_COMMAND if wparam >> 16 == 0 => {
            match wparam & 0xffff {
                IDS_SIGN_IN => st.advance(hwnd),
                IDS_CANCEL | 2 => {
                    DestroyWindow(hwnd);
                }
                _ => {}
            }
            0
        }
        WM_CLOSE => {
            DestroyWindow(hwnd);
            0
        }
        WM_DESTROY => {
            let main = GetWindowLongPtrW(st.main_hwnd, GWLP_USERDATA) as *mut AppState;
            if !main.is_null() {
                if !st.complete {
                    (*main).pending = None;
                }
                (*main).settings_hwnd = null_mut();
                EnableWindow(st.main_hwnd, 1);
                SetFocus(st.main_hwnd);
            }
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
            DeleteObject(st.bg_brush as _);
            DeleteObject(st.input_brush as _);
            drop(Box::from_raw(ptr));
            0
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

fn get_window_text(hwnd: HWND) -> String {
    unsafe {
        let len = GetWindowTextLengthW(hwnd);
        if len <= 0 {
            return String::new();
        }
        let mut buf = vec![0u16; len as usize + 1];
        let got = GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32);
        String::from_utf16_lossy(&buf[..got.max(0) as usize])
    }
}

fn shell_open(target: &str) {
    let op = to_wide("open");
    let t = to_wide(target);
    unsafe {
        ShellExecuteW(null_mut(), op.as_ptr(), t.as_ptr(), null(), null(), SW_SHOW);
    }
}

fn read_clipboard_text(hwnd: HWND) -> Option<String> {
    unsafe {
        if OpenClipboard(hwnd) == 0 {
            return None;
        }
        let handle = GetClipboardData(CF_UNICODETEXT);
        let result = if !handle.is_null() {
            let ptr = GlobalLock(handle) as *const u16;
            if !ptr.is_null() {
                let mut len = 0usize;
                while *ptr.add(len) != 0 {
                    len += 1;
                    if len > 8192 {
                        break;
                    }
                }
                let s = String::from_utf16_lossy(std::slice::from_raw_parts(ptr, len));
                GlobalUnlock(handle);
                Some(s)
            } else {
                None
            }
        } else {
            None
        };
        CloseClipboard();
        result
    }
}

fn write_clipboard_text(hwnd: HWND, text: &str) {
    let wide = to_wide(text);
    let bytes = wide.len() * 2;
    unsafe {
        if OpenClipboard(hwnd) == 0 {
            return;
        }
        EmptyClipboard();
        let hmem = GlobalAlloc(GMEM_MOVEABLE, bytes);
        if !hmem.is_null() {
            let dst = GlobalLock(hmem) as *mut u16;
            if !dst.is_null() {
                std::ptr::copy_nonoverlapping(wide.as_ptr(), dst, wide.len());
                GlobalUnlock(hmem);
                SetClipboardData(CF_UNICODETEXT, hmem);
            }
        }
        CloseClipboard();
    }
}

// Standard cue banners can disappear on dark, unthemed Windows edit controls.
unsafe extern "system" fn cue(
    hwnd: HWND,
    msg: u32,
    w: WPARAM,
    l: LPARAM,
    id: usize,
    _: usize,
) -> LRESULT {
    use windows_sys::Win32::{
        Graphics::Gdi::{GetDC, ReleaseDC},
        UI::Shell::DefSubclassProc,
    };
    let result = DefSubclassProc(hwnd, msg, w, l);
    if matches!(msg, WM_PAINT | 0x318) && GetWindowTextLengthW(hwnd) == 0 {
        let dc = if msg == WM_PAINT {
            GetDC(hwnd)
        } else {
            w as HDC
        };
        if !dc.is_null() {
            let mut rect: RECT = std::mem::zeroed();
            GetClientRect(hwnd, &mut rect);
            rect.left += scale(3, GetDpiForWindow(hwnd));
            let font = SendMessageW(hwnd, 0x31, 0, 0) as _;
            draw_text(
                dc,
                font,
                if id == 1 {
                    "Workshop link or item ID"
                } else {
                    "Search wallpapers or paste a Steam link"
                },
                rect,
                COL_TEXT_MUTED,
                DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
            );
            if msg == WM_PAINT {
                ReleaseDC(hwnd, dc);
            }
        }
    }
    result
}

/// Maps saved (non-cache, non-loose) Workshop item IDs to whether the local entry is playable.
/// Runs in O(library + page_items) instead of scanning the library once per page card.
fn compute_saved_states(
    library: &[WallpaperEntry],
    page_items: &[crate::workshop_browse::BrowseItem],
) -> HashMap<String, bool> {
    let mut saved: HashMap<String, bool> = HashMap::with_capacity(library.len());
    let mut idless: HashMap<(&str, u64), bool> = HashMap::new();
    for entry in library {
        if entry.loose || entry.is_from_cache {
            continue;
        }
        let playable = entry.playable() && entry.main_file.is_some();
        if !entry.item_id.is_empty() {
            saved
                .entry(entry.item_id.clone())
                .and_modify(|p| *p |= playable)
                .or_insert(playable);
        } else if entry.size_bytes > 0 {
            idless
                .entry((entry.title.as_str(), entry.size_bytes))
                .and_modify(|p| *p |= playable)
                .or_insert(playable);
        }
    }
    if !idless.is_empty() {
        for item in page_items {
            if item.file_size == 0 || saved.contains_key(&item.item_id) {
                continue;
            }
            if let Some(&playable) = idless.get(&(item.title.as_str(), item.file_size)) {
                saved.insert(item.item_id.clone(), playable);
            }
        }
    }
    saved
}

#[cfg(test)]
mod saved_state_tests {
    use super::*;
    use crate::workshop_browse::BrowseItem;

    fn entry(id: &str, title: &str, ty: &str, main: Option<&str>, size: u64, loose: bool, cache: bool) -> WallpaperEntry {
        WallpaperEntry {
            folder: PathBuf::from("dir"),
            loose,
            item_id: id.into(),
            title: title.into(),
            wallpaper_type: ty.into(),
            main_file: main.map(PathBuf::from),
            preview_file: None,
            description: String::new(),
            tags: vec![],
            size_bytes: size,
            is_from_cache: cache,
        }
    }

    fn item(id: &str, title: &str, tag: &str, size: u64) -> BrowseItem {
        BrowseItem {
            item_id: id.into(),
            title: title.into(),
            preview_url: String::new(),
            file_size: size,
            tags: vec![tag.into()],
            favorited: 0,
            star_rating: 0,
            author: String::new(),
            views: 0,
            votes: 0,
            subscriptions: 0,
            updated: 0,
        }
    }

    #[test]
    fn saved_states_match_local_playability_not_steam_tags() {
        let lib = vec![
            // Steam tags it "Video", but local project.json is Application -> Folder (false)
            entry("101", "FakeVideo", "application", Some("a.html"), 500, false, false),
            // Steam has no type tag ("ITEM"), but local project.json is Video with mp4 -> Apply (true)
            entry("102", "RealVideo", "video", Some("b.mp4"), 800, false, false),
            // Scene missing main_file -> Folder (false)
            entry("103", "BrokenScene", "scene", None, 200, false, false),
            // Loose file and cache entry must never appear saved
            entry("104", "Cached", "video", Some("c.mp4"), 300, false, true),
            entry("", "Loose", "gif", Some("d.gif"), 400, true, false),
            // ID-less project matched by (title, size)
            entry("", "NoId", "web", Some("index.html"), 900, false, false),
        ];
        let page = vec![
            item("101", "FakeVideo", "Video", 500),
            item("102", "RealVideo", "Other", 800),
            item("103", "BrokenScene", "Scene", 200),
            item("104", "Cached", "Video", 300),
            item("105", "Loose", "Video", 400),
            item("106", "NoId", "Web", 900),
        ];
        let map = compute_saved_states(&lib, &page);
        assert_eq!(map.get("101"), Some(&false));
        assert_eq!(map.get("102"), Some(&true));
        assert_eq!(map.get("103"), Some(&false));
        assert_eq!(map.get("104"), None);
        assert_eq!(map.get("105"), None);
        assert_eq!(map.get("106"), Some(&true));
    }

    #[test]
    fn apply_error_formats_real_reason_and_fallback() {
        let (status, log) = format_apply_error(Some("scene"), Some("Renderer failed: missing shaders/common.h"));
        assert!(status.contains("Renderer failed: missing shaders/common.h"));
        assert!(log.contains("missing shaders/common.h"));
        let long = "x".repeat(300);
        let (status_long, log_long) = format_apply_error(Some("web"), Some(&long));
        assert!(status_long.chars().count() <= 190);
        assert!(status_long.ends_with('…'));
        assert!(log_long.contains(&long));
        let (fallback, _) = format_apply_error(Some("scene"), None);
        assert!(fallback.contains("Scene render failed"));
    }
}

fn read_luma_import_error() -> Option<String> {
    let root = crate::config::app_data_dir().parent()?.to_path_buf();
    let raw = std::fs::read_to_string(root.join("pending.err")).ok()?;
    let cleaned: String = raw
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    (!cleaned.is_empty()).then_some(cleaned)
}

fn format_apply_error(kind: Option<&str>, detail: Option<&str>) -> (String, String) {
    if let Some(reason) = detail.map(str::trim).filter(|s| !s.is_empty()) {
        let prefix = "Import failed: ";
        let full = format!("{prefix}{reason}");
        let status = if full.chars().count() > 180 {
            let mut s: String = full.chars().take(179).collect();
            while s.ends_with(' ') {
                s.pop();
            }
            s.push('…');
            s
        } else {
            full.clone()
        };
        return (status, full);
    }
    let fallback = match kind {
        Some("scene") => "Experimental Scene render failed. Check tools\\LumaRender.exe, tools\\ffmpeg.exe, and project assets. Previous loop unchanged.",
        Some("web") => "Experimental Web render failed. Check tools\\LumaRender.exe, tools\\ffmpeg.exe, and HTML assets. Previous loop unchanged.",
        _ => "Wallpaper could not be prepared. Check media format and tools\\ffmpeg.exe. Previous loop unchanged.",
    };
    (fallback.to_string(), fallback.to_string())
}
