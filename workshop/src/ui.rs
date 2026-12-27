use std::collections::HashSet;
use std::ffi::c_void;
use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use windows_sys::Win32::Foundation::{COLORREF, HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Dwm::{DwmSetWindowAttribute, DWMWA_USE_IMMERSIVE_DARK_MODE};
use windows_sys::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MonitorFromPoint, MonitorFromRect, MonitorFromWindow, UpdateWindow, MONITORINFO,
    MONITOR_DEFAULTTONEAREST, MONITOR_DEFAULTTOPRIMARY,
    BeginPaint, BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, CreateSolidBrush, DeleteDC,
    DeleteObject, EndPaint, FillRect, InvalidateRect, SelectObject, SetBkColor, SetTextColor,
    DT_CALCRECT, DT_CENTER, DT_END_ELLIPSIS, DT_LEFT, DT_NOPREFIX, DT_SINGLELINE, DT_VCENTER,
    DT_WORDBREAK, HBRUSH, HDC, PAINTSTRUCT, SRCCOPY,
};
use windows_sys::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, GetClipboardData, OpenClipboard, SetClipboardData,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE};
use windows_sys::Win32::UI::HiDpi::GetDpiForWindow;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    EnableWindow, SetFocus, TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT,
};
use windows_sys::Win32::UI::Shell::ShellExecuteW;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetClientRect, GetMessageW,
    GetWindowPlacement, IsIconic, IsZoomed, SW_SHOWMAXIMIZED, SW_SHOWNORMAL,
    WINDOWPLACEMENT, WPF_RESTORETOMAXIMIZED,
    GetWindowLongPtrW, GetWindowRect, GetWindowTextLengthW, GetWindowTextW, LoadCursorW, LoadIconW,
    MessageBoxW, MoveWindow, PostMessageW, PostQuitMessage, RegisterClassW, SendMessageW,
    SetWindowLongPtrW, SetWindowTextW, ShowWindow, TranslateMessage, CREATESTRUCTW,
    EN_CHANGE, ES_AUTOHSCROLL, ES_AUTOVSCROLL, ES_MULTILINE, ES_READONLY, GWLP_USERDATA, IDC_ARROW,
    IDC_HAND, MB_ICONWARNING, MB_YESNO, MSG, SW_HIDE, SW_SHOW, WM_APP, WM_CLOSE, WM_COMMAND,
    WM_CREATE, WM_CTLCOLORBTN, WM_CTLCOLOREDIT, WM_CTLCOLORSTATIC, WM_DESTROY, WM_DPICHANGED,
    WM_ERASEBKGND, WM_GETMINMAXINFO, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_MOUSEWHEEL,
    WM_PAINT, WM_SIZE, WNDCLASSW, WS_CAPTION, WS_CHILD, WS_CLIPCHILDREN, WS_EX_DLGMODALFRAME,
    WS_OVERLAPPEDWINDOW, WS_SYSMENU, WS_TABSTOP, WS_VISIBLE, WS_VSCROLL,
};

use crate::browse_ui::{
    BrowseAction, BrowseDoneMsg, BrowseHit, BrowseState, BrowseThumbMsg, WM_APP_BROWSE_DONE,
    WM_APP_BROWSE_THUMB,
};
use crate::config::{centered_window_rect, clamp_window_rect, AppConfig, DEFAULT_WINDOW_HEIGHT, DEFAULT_WINDOW_WIDTH};
use crate::image_util::{
    decode_bytes_to_thumbnail, decode_file_to_thumbnail, OwnedBitmap, ThumbnailCache,
};
use crate::library::{find_existing_item_folder, scan_directory, WallpaperEntry};
use crate::parser::{format_bytes, parse_workshop_input};
use crate::steam_api::{download_bytes, fetch_workshop_details, WorkshopMetadata};
use crate::steamcmd::{
    default_install_dir, detect_cached_steam_account, detect_steamcmd, download_workshop_item,
    import_existing_folder, install_steamcmd, launch_interactive_login, workshop_content_dir,
    DownloadError, DownloadOutcome, DownloadRequest,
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
const IDC_PATH_EDIT: usize = 102;
const IDC_LOG_EDIT: usize = 103;
const IDC_SEARCH_EDIT: usize = 104;

// Windows edit & mouse messages
const EM_SETSEL: u32 = 0x00B1;
const EM_SETCUEBANNER: u32 = 0x1501;
const WM_MOUSELEAVE: u32 = 0x02A3;
const CF_UNICODETEXT: u32 = 13;
const TIMER_PROGRESS_ANIM: usize = 1;

// Settings dialog control IDs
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
    SteamCmdPill,
    SettingsBtn,
    PasteBtn,
    FetchBtn,
    BrowseBtn,
    OpenOutBtn,
    DownloadBtn,
    ToggleLogBtn,
    PreviewFolderBtn,
    PreviewOpenBtn,
    PreviewCopyIdBtn,
    RefreshLibBtn,
    LogCopyBtn,
    LogClearBtn,
    LibRow(usize),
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
    steamcmd_pill: RECT,
    settings_btn: RECT,
    input_card: RECT,
    url_box: RECT,
    paste_btn: RECT,
    fetch_btn: RECT,
    path_box: RECT,
    browse_btn: RECT,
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
    login: Option<std::process::Child>,
    pending: Option<(String, String, String, u64)>,
    applying: bool,
    hwnd: HWND,
    dpi: u32,
    fonts: FontSet,
    bg_brush: HBRUSH,
    input_brush: HBRUSH,
    surface_brush: HBRUSH,

    url_edit: HWND,
    path_edit: HWND,
    log_edit: HWND,
    suppress_url_change: bool,

    config: AppConfig,
    steamcmd_path: Option<PathBuf>,
    cached_account: Option<String>,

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
    thumb_cache: ThumbnailCache,
    inflight_thumbs: HashSet<String>,
    scroll_y: i32,

    // UI interaction
    active_tab: ActiveTab,
    browse: BrowseState,
    layout: Layout,
    log_open: bool,
    logs: Vec<String>,
    hovered: HitId,
    pressed: HitId,
    tracking_mouse: bool,
    settings_hwnd: HWND,
}

struct SettingsState {
    main_hwnd: HWND,
    dpi: u32,
    _fonts: FontSet,
    bg_brush: HBRUSH,
    input_brush: HBRUSH,
    user_edit: HWND,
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
            if msg.message == 0x100 && msg.wParam == 13 {
                let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut AppState;
                if !ptr.is_null() && msg.hwnd == (*ptr).browse.search_edit {
                    (*ptr).search();
                    continue;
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
        (mi.rcWork.left, mi.rcWork.top, mi.rcWork.right, mi.rcWork.bottom)
    } else {
        (0, 0, 1920, 1040)
    }
}

unsafe fn primary_monitor_work_area() -> (i32, i32, i32, i32) {
    let hmon = MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY);
    let mut mi: MONITORINFO = std::mem::zeroed();
    mi.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
    if !hmon.is_null() && GetMonitorInfoW(hmon, &mut mi) != 0 {
        (mi.rcWork.left, mi.rcWork.top, mi.rcWork.right, mi.rcWork.bottom)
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
            return Some((wr.left, wr.top, wr.right - wr.left, wr.bottom - wr.top, false));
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
        let url_cue = to_wide("Paste Steam Workshop link, WorkshopFetch URL, or item ID…");
        SendMessageW(url_edit, EM_SETCUEBANNER, 1, url_cue.as_ptr() as LPARAM);

        let path_edit = CreateWindowExW(
            0,
            edit_class.as_ptr(),
            to_wide(&config.save_dir).as_ptr(),
            ES_READONLY as u32 | WS_CHILD | WS_VISIBLE | WS_TABSTOP | ES_AUTOHSCROLL as u32,
            0,
            0,
            100,
            24,
            hwnd,
            IDC_PATH_EDIT as _,
            hinst,
            null_mut(),
        );
        SendMessageW(
            path_edit,
            0x0030, /* WM_SETFONT */
            fonts.body as WPARAM,
            1,
        );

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
        let search_cue = to_wide("Search by title or theme, or paste a Steam Workshop link");
        SendMessageW(
            search_edit,
            EM_SETCUEBANNER,
            1,
            search_cue.as_ptr() as LPARAM,
        );

        let init_status = if steamcmd_path.is_some() {
            "Video wallpapers play in Luma. Select a preview for Steam details."
        } else {
            "Preparing Steam automatically…"
        };
        let init_tone = if steamcmd_path.is_some() {
            StatusTone::Neutral
        } else {
            StatusTone::Warning
        };

        let mut state = Box::new(AppState {
            login: None,
            pending: None,
            applying: false,
            hwnd,
            dpi,
            fonts,
            bg_brush,
            input_brush,
            surface_brush,
            url_edit,
            path_edit,
            log_edit,
            suppress_url_change: false,
            config,
            steamcmd_path,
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
            thumb_cache: ThumbnailCache::new(36),
            inflight_thumbs: HashSet::new(),
            scroll_y: 0,
            active_tab: ActiveTab::Downloader,
            browse: BrowseState::new(search_edit),
            layout: Layout::default(),
            log_open: false,
            logs: Vec::new(),
            hovered: HitId::None,
            pressed: HitId::None,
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
            state.push_log(
                "SteamCMD not detected yet. Use 'Setup SteamCMD' to install from Valve."
                    .to_string(),
            );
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
         if state.applying{state.applying=false;
          if wparam!=0{state.set_status("Wallpaper applied. Close Luma to keep only the tray player.", StatusTone::Success);}
          else{state.set_status("Wallpaper could not be prepared. Your previous loop is unchanged.",StatusTone::Error);}
          InvalidateRect(hwnd,null(),0);
         }0
        }
        0x0113 /* WM_TIMER */ => {
        if wparam==2 && state.settings_hwnd.is_null() && state.active_tab==ActiveTab::Workshop && !state.browse.loading && state.browse.scroll_y==0 && state.browse.query.page==1 && !state.busy_download && windows_sys::Win32::UI::WindowsAndMessaging::IsIconic(hwnd)==0 {
          let txt=get_window_text(state.browse.search_edit);
          if txt.trim()==state.browse.query.search_text{state.browse.start_fetch(hwnd,state.config.default_app_id.clone(),txt,false);}
        }
        if wparam==3 && state.login.as_mut().is_some_and(|p|!matches!(p.try_wait(),Ok(None))){
          windows_sys::Win32::UI::WindowsAndMessaging::KillTimer(hwnd,3);
          state.login=None;
          state.cached_account=state.steamcmd_path.as_deref().and_then(detect_cached_steam_account);
          if state.cached_account.is_some(){
            state.set_status("Steam session detected.",StatusTone::Success);
            if let Some((id,app,title,size))=state.pending.take(){state.start_download_for_item(id,app,title,size);}
          }else{state.set_status("Steam did not save a session. Sign in to try again.",StatusTone::Warning);}
          InvalidateRect(hwnd,null(),0);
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
                SendMessageW(state.path_edit, 0x0030, state.fonts.body as WPARAM, 1);
                SendMessageW(state.log_edit, 0x0030, state.fonts.mono as WPARAM, 1);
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
        WM_MOUSEMOVE => {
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
            }
            InvalidateRect(hwnd, null(), 0);
            0
        }
        WM_LBUTTONUP => {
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
                        state.set_status("Saved to your library. Select Use wallpaper to play a video.",StatusTone::Success);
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
                if state.active_tab == ActiveTab::Downloader {
                    InvalidateRect(hwnd, &state.layout.lib_viewport, 0);
                }
            }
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
    fn apply(&mut self, media: &Path) {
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
        unsafe {
            let player = FindWindowW(to_wide("LumaTray").as_ptr(), null());
            if !player.is_null() {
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
        }
        if ok == 1 {
            self.applying = true;
            self.set_status("Preparing your wallpaper…", StatusTone::Info);
        } else {
            self.set_status(
                "Use a local video or GIF. Wait for any active import to finish.",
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
        let pad = scale(18, d);
        let inner_w = (w - pad * 2).max(200);
        let mut l = Layout {
            client_w: w,
            client_h: h,
            ..Layout::default()
        };

        // Header
        let header_h = scale(52, d);
        l.header_rect = RECT {
            left: 0,
            top: 0,
            right: w,
            bottom: header_h,
        };
        let settings_w = scale(84, d);
        let pill_h = scale(30, d);
        let pill_y = (header_h - pill_h) / 2;
        l.settings_btn = RECT {
            left: w - pad - settings_w,
            top: pill_y,
            right: w - pad,
            bottom: pill_y + pill_h,
        };
        let pill_w = if self.active_login_label().is_some() {
            scale(190, d)
        } else {
            scale(148, d)
        };
        l.steamcmd_pill = RECT {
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
        let card_pad = scale(14, d);
        let input_h = scale(34, d);
        let row1_label_y = header_h + scale(10, d) + card_pad;
        let row1_y = row1_label_y + scale(18, d);
        let row2_label_y = row1_y + input_h + scale(10, d);
        let row2_y = row2_label_y + scale(18, d);
        let row3_y = row2_y + input_h + scale(12, d);
        let action_h = scale(36, d);
        let input_card_bottom = row3_y + action_h + card_pad;
        l.input_card = RECT {
            left: pad,
            top: header_h + scale(10, d),
            right: pad + inner_w,
            bottom: input_card_bottom,
        };

        let fetch_w = scale(74, d);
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

        let open_out_w = scale(68, d);
        let browse_w = scale(84, d);
        l.open_out_btn = RECT {
            left: l.input_card.right - card_pad - open_out_w,
            top: row2_y,
            right: l.input_card.right - card_pad,
            bottom: row2_y + input_h,
        };
        l.browse_btn = RECT {
            left: l.open_out_btn.left - gap - browse_w,
            top: row2_y,
            right: l.open_out_btn.left - gap,
            bottom: row2_y + input_h,
        };
        l.path_box = RECT {
            left: l.input_card.left + card_pad,
            top: row2_y,
            right: l.browse_btn.left - gap,
            bottom: row2_y + input_h,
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
            left: pad,
            top: prev_top,
            right: pad + inner_w,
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
                left: pad,
                top: h - pad - log_h,
                right: pad + inner_w,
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
            left: pad,
            top: lib_top,
            right: pad + inner_w,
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
            left: l.lib_card.right - scale(10, d),
            top: l.lib_viewport.top,
            right: l.lib_card.right - scale(4, d),
            bottom: l.lib_viewport.bottom,
        };

        // Position native child EDIT controls cleanly inside rounded shells
        let ex_pad = scale(10, d);
        let edit_h = scale(20, d);
        let url_ey = l.url_box.top + (input_h - edit_h) / 2 + scale(1, d);
        let path_ey = l.path_box.top + (input_h - edit_h) / 2 + scale(1, d);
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
                MoveWindow(
                    self.path_edit,
                    l.path_box.left + ex_pad,
                    path_ey,
                    (l.path_box.right - l.path_box.left - ex_pad * 2).max(20),
                    edit_h,
                    1,
                );
                ShowWindow(self.url_edit, SW_SHOW);
                ShowWindow(self.path_edit, SW_SHOW);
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
                ShowWindow(self.path_edit, SW_HIDE);
                ShowWindow(self.log_edit, SW_HIDE);
            }
        }

        self.browse.recompute_layout(w, h, header_h, d, !show_dl);
        self.layout = l;
        let max_s = self.max_scroll_y();
        if self.scroll_y > max_s {
            self.scroll_y = max_s;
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

    fn row_rects(&self, idx: usize) -> (RECT, RECT, RECT, RECT) {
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
        (row, action, folder, del)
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
        if point_in_rect(x, y, l.steamcmd_pill) {
            return HitId::SteamCmdPill;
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
        if point_in_rect(x, y, l.steamcmd_pill) {
            return HitId::SteamCmdPill;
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
        if point_in_rect(x, y, l.browse_btn) {
            return HitId::BrowseBtn;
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
                let (row, action, folder, del) = self.row_rects(idx);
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

    fn preview_local_folder(&self) -> Option<PathBuf> {
        match &self.preview {
            PreviewSource::Local(e) => Some(e.folder.clone()),
            PreviewSource::Remote(m) => {
                if let Some(entry) = self
                    .library
                    .iter()
                    .find(|e| e.matches_item(&m.item_id, &m.title, m.file_size))
                {
                    return Some(entry.folder.clone());
                }
                find_existing_item_folder(&self.config.save_path_buf(), &m.item_id).or_else(|| {
                    self.steamcmd_path.as_ref().and_then(|exe| {
                        let p = workshop_content_dir(exe, &m.app_id).join(&m.item_id);
                        if p.is_dir() {
                            Some(p)
                        } else {
                            None
                        }
                    })
                })
            }
            PreviewSource::None => None,
        }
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

    fn handle_click(&mut self, hit: HitId) {
        match hit {
            HitId::None => {}
            HitId::TabDownloader => self.switch_tab(ActiveTab::Downloader),
            HitId::TabWorkshop => self.switch_tab(ActiveTab::Workshop),
            HitId::SteamCmdPill => {
                if self.steamcmd_path.is_some() {
                    self.open_settings_dialog();
                } else {
                    self.start_install_steamcmd();
                }
            }
            HitId::SettingsBtn => {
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
            HitId::BrowseBtn => self.refresh_library(),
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
            HitId::PreviewOpenBtn => match &self.preview.clone() {
                PreviewSource::Local(e) => {
                    if !e.wallpaper_type.eq_ignore_ascii_case("video") {
                        shell_open(&e.folder.to_string_lossy());
                    } else if e.is_from_cache {
                        self.import_entry(e.clone());
                    } else if let Some(ref media) = e.main_file {
                        self.apply(media);
                    } else {
                        shell_open(&e.folder.to_string_lossy());
                    }
                }
                PreviewSource::Remote(m) => {
                    if let Some(dir) = self.preview_local_folder() {
                        if let Some(entry) = crate::library::inspect_wallpaper_folder(&dir, false) {
                            if let Some(ref media) = entry.main_file {
                                self.apply(media);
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
                self.refresh_library();
                self.set_status("Library refreshed.", StatusTone::Neutral);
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
            HitId::LibRow(idx) => {
                self.select_library_item(idx);
            }
            HitId::LibRowFolder(idx) => {
                if let Some(entry) = self.library.get(idx) {
                    shell_open(&entry.folder.to_string_lossy());
                }
            }
            HitId::LibRowAction(idx) => {
                self.select_library_item(idx);
                if let Some(entry) = self.library.get(idx).cloned() {
                    if !entry.wallpaper_type.eq_ignore_ascii_case("video") {
                        shell_open(&entry.folder.to_string_lossy());
                    } else if entry.is_from_cache {
                        self.import_entry(entry);
                    } else if let Some(ref media) = entry.main_file {
                        self.apply(media);
                    } else {
                        shell_open(&entry.folder.to_string_lossy());
                    }
                }
            }
            HitId::LibRowDelete(idx) => {
                if let Some(entry) = self.library.get(idx).cloned() {
                    let msg = to_wide(&format!(
                        "Delete this wallpaper folder permanently?\n\n{}\n{}",
                        entry.title,
                        entry.folder.display()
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
                        match std::fs::remove_dir_all(&entry.folder) {
                            Ok(_) => {
                                self.push_log(format!("Deleted {}", entry.folder.display()));
                                self.set_status("Deleted wallpaper folder.", StatusTone::Neutral);
                                self.selected_lib_idx = None;
                                if matches!(&self.preview, PreviewSource::Local(p) if p.folder == entry.folder)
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
            if let Some(media) = e
                .main_file
                .filter(|_| e.wallpaper_type.eq_ignore_ascii_case("video"))
            {
                self.apply(&media);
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
        if self.login.is_some() {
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

        self.library = items;
        if let Some(sel) = self.selected_lib_idx {
            if sel >= self.library.len() {
                self.selected_lib_idx = None;
            }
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
            .and_then(|p| decode_file_to_thumbnail(p, target_w, target_h, COL_THUMB_BG_ARGB));
        self.preview = PreviewSource::Local(entry);
    }

    fn ensure_row_thumb(&mut self, entry: &WallpaperEntry, tw: i32, th: i32) {
        let Some(ref path) = entry.preview_file else {
            return;
        };
        let key = format!("{}|{}x{}", path.display(), tw, th);
        if self.thumb_cache.get(&key).is_some() || self.inflight_thumbs.contains(&key) {
            return;
        }
        self.inflight_thumbs.insert(key.clone());
        let p = path.clone();
        let hwnd_raw = self.hwnd as usize;
        std::thread::spawn(move || {
            let bitmap = decode_file_to_thumbnail(&p, tw, th, COL_THUMB_BG_ARGB);
            post_boxed(
                hwnd_raw as HWND,
                WM_APP_LIB_THUMB,
                LibThumbMsg { key, bitmap },
            );
        });
    }

    fn open_settings_dialog(&mut self) {
        if self.login.is_some() || self.busy_download || self.busy_install {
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
        let title = to_wide("Luma  •  Steam sign-in");
        let hinst = unsafe { GetModuleHandleW(null()) };
        let d = self.dpi;
        let dw = scale(500, d);
        let dh = scale(244, d);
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
            unsafe { EnableWindow(self.hwnd, 0) };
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
                    let mut saved_ids: HashSet<String> = self
                        .library
                        .iter()
                        .filter(|e| !e.is_from_cache && !e.item_id.is_empty())
                        .map(|e| e.item_id.clone())
                        .collect();
                    if let Some(page) = &self.browse.page_data {
                        for item in &page.items {
                            if self
                                .library
                                .iter()
                                .any(|e| e.matches_item(&item.item_id, &item.title, item.file_size))
                            {
                                saved_ids.insert(item.item_id.clone());
                            }
                        }
                    }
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
                        "Click Download on any wallpaper — saves straight to your folder."
                    } else {
                        self.status_text.as_str()
                    };
                    self.browse.paint(
                        self.hwnd,
                        mem_dc,
                        &canvas,
                        &self.fonts,
                        d,
                        &saved_ids,
                        self.active_download_id.as_deref(),
                        self.busy_download || self.busy_install,
                        self.progress_fraction,
                        self.progress_indeterminate,
                        self.progress_phase,
                        browse_status,
                        status_col,
                    );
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
        let pad = scale(18, d);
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
            right: l.steamcmd_pill.left - scale(12, d),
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

        // Keep the live catalog first.
        canvas.fill_stroke_round_rect(
            l.tab_group,
            scale(8, d) as f32,
            COL_INPUT_BG_ARGB,
            COL_BORDER_SUBTLE_ARGB,
            1.0,
        );
        let draw_tab = |rect: RECT, label: &str, active: bool, hovered: bool| {
            if active {
                canvas.fill_round_rect(rect, scale(6, d) as f32, COL_ACCENT_ARGB);
            } else if hovered {
                canvas.fill_round_rect(rect, scale(6, d) as f32, COL_SURFACE_HOVER_ARGB);
            }
            draw_text(
                hdc,
                self.fonts.small_semi,
                label,
                rect,
                if active {
                    COL_TEXT_WHITE
                } else if hovered {
                    COL_TEXT_PRIMARY
                } else {
                    COL_TEXT_SECONDARY
                },
                DT_CENTER | DT_VCENTER | DT_SINGLELINE,
            );
        };
        draw_tab(
            l.tab_downloader,
            "Library",
            self.active_tab == ActiveTab::Downloader,
            self.hovered == HitId::TabDownloader,
        );
        draw_tab(
            l.tab_workshop,
            "Workshop",
            self.active_tab == ActiveTab::Workshop,
            self.hovered == HitId::TabWorkshop,
        );

        // SteamCMD status pill
        let has_sc = self.steamcmd_path.is_some();
        let pill_hov = self.hovered == HitId::SteamCmdPill;
        let ready_label = if let Some(acc) = self.active_login_label() {
            format!("Steam · {acc}")
        } else {
            "Not signed in".to_string()
        };
        let (pill_bg, dot_col, text_col, label) = if has_sc && self.active_login_label().is_none() {
            (
                COL_SURFACE_ALT_ARGB,
                COL_ACCENT_ARGB,
                COL_TEXT_SECONDARY,
                ready_label.as_str(),
            )
        } else if has_sc {
            (
                if pill_hov {
                    COL_SURFACE_HOVER_ARGB
                } else {
                    COL_SUCCESS_BG_ARGB
                },
                COL_SUCCESS_ARGB,
                COL_SUCCESS,
                ready_label.as_str(),
            )
        } else {
            (
                if pill_hov {
                    COL_SURFACE_HOVER_ARGB
                } else {
                    COL_WARNING_BG_ARGB
                },
                COL_WARNING_ARGB,
                COL_WARNING,
                "Preparing Steam",
            )
        };
        canvas.fill_stroke_round_rect(
            l.steamcmd_pill,
            scale(15, d) as f32,
            pill_bg,
            if has_sc {
                COL_BORDER_SUBTLE_ARGB
            } else {
                COL_WARNING_ARGB
            },
            1.0,
        );
        canvas.fill_circle(
            (l.steamcmd_pill.left + scale(14, d)) as f32,
            ((l.steamcmd_pill.top + l.steamcmd_pill.bottom) / 2) as f32,
            scale(4, d) as f32,
            dot_col,
        );
        let pill_txt = RECT {
            left: l.steamcmd_pill.left + scale(24, d),
            top: l.steamcmd_pill.top,
            right: l.steamcmd_pill.right - scale(8, d),
            bottom: l.steamcmd_pill.bottom,
        };
        draw_text(
            hdc,
            self.fonts.small_semi,
            label,
            pill_txt,
            text_col,
            DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX,
        );

        // Settings button
        self.draw_secondary_button(
            hdc,
            canvas,
            l.settings_btn,
            if self.cached_account.is_some() {
                "Account"
            } else {
                "Sign in"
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

        let card_pad = scale(14, d);
        let lbl1 = RECT {
            left: l.url_box.left,
            top: l.url_box.top - scale(18, d),
            right: l.url_box.left + scale(240, d),
            bottom: l.url_box.top - scale(2, d),
        };
        draw_text(
            hdc,
            self.fonts.micro,
            "WORKSHOP URL OR ITEM ID",
            lbl1,
            COL_TEXT_SECONDARY,
            DT_LEFT | DT_VCENTER | DT_SINGLELINE,
        );
        let hint1 = RECT {
            left: l.input_card.left + card_pad + scale(200, d),
            top: lbl1.top,
            right: l.input_card.right - card_pad,
            bottom: lbl1.bottom,
        };
        draw_text(
            hdc,
            self.fonts.micro,
            "Paste a Workshop link to see the preview",
            hint1,
            COL_TEXT_MUTED,
            windows_sys::Win32::Graphics::Gdi::DT_RIGHT | DT_VCENTER | DT_SINGLELINE,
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
            if self.fetching_meta { "…" } else { "Fetch" },
            self.hovered == HitId::FetchBtn,
            self.pressed == HitId::FetchBtn,
            d,
        );

        let lbl2 = RECT {
            left: l.path_box.left,
            top: l.path_box.top - scale(18, d),
            right: l.path_box.right,
            bottom: l.path_box.top - scale(2, d),
        };
        draw_text(
            hdc,
            self.fonts.micro,
            "LOCAL LIBRARY",
            lbl2,
            COL_TEXT_SECONDARY,
            DT_LEFT | DT_VCENTER | DT_SINGLELINE,
        );
        canvas.fill_stroke_round_rect(
            l.path_box,
            scale(7, d) as f32,
            COL_INPUT_BG_ARGB,
            COL_BORDER_ARGB,
            1.0,
        );
        self.draw_secondary_button(
            hdc,
            canvas,
            l.browse_btn,
            "Rescan",
            self.hovered == HitId::BrowseBtn,
            self.pressed == HitId::BrowseBtn,
            d,
        );
        self.draw_secondary_button(
            hdc,
            canvas,
            l.open_out_btn,
            "Open",
            self.hovered == HitId::OpenOutBtn,
            self.pressed == HitId::OpenOutBtn,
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
        canvas.fill_round_rect(pb, pr, COL_INPUT_BG_ARGB);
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
            top: pb.bottom + scale(4, d),
            right: pb.right,
            bottom: l.download_btn.bottom,
        };
        draw_text(
            hdc,
            self.fonts.small,
            &self.status_text,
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

        // Thumbnail
        if let Some(ref bmp) = self.preview_thumb {
            canvas.draw_bitmap_rounded(bmp.hbitmap, l.preview_thumb, scale(8, d) as f32);
            canvas.stroke_round_rect(l.preview_thumb, scale(8, d) as f32, COL_BORDER_ARGB, 1.0);
        } else {
            let ph_label = match &self.preview {
                PreviewSource::None => "No preview loaded",
                _ => "No thumbnail",
            };
            draw_placeholder_thumb(hdc, canvas, l.preview_thumb, d, ph_label, self.fonts.small);
        }

        let info_x = l.preview_thumb.right + scale(16, d);
        let info_r = l.preview_card.right - scale(14, d);

        match &self.preview {
            PreviewSource::None => {
                draw_text(
                    hdc,
                    self.fonts.heading,
                    "Paste a Workshop link to preview & download",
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
                    "Works with Steam Community links, WorkshopFetch download URLs, or SteamCMD commands. Everything runs silently without opening a terminal.",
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
                    if self.preview_local_folder().is_some() {
                        ("Use wallpaper", Some("In Local Files"))
                    } else {
                        ("Open on Steam", None)
                    },
                    self.preview_local_folder().is_some(),
                );
            }
            PreviewSource::Local(entry) => {
                let primary_lbl = if !entry.wallpaper_type.eq_ignore_ascii_case("video") {
                    "Open folder"
                } else if entry.is_from_cache {
                    "Move to Folder"
                } else {
                    "Use wallpaper"
                };
                let status_pill = if entry.is_from_cache {
                    Some("SteamCMD Cache")
                } else {
                    Some("Downloaded")
                };
                self.paint_preview_details(
                    hdc,
                    canvas,
                    d,
                    info_x,
                    info_r,
                    &entry.title,
                    &entry.item_id,
                    &entry.wallpaper_type.to_ascii_uppercase(),
                    Some(format_bytes(entry.size_bytes)),
                    entry.tags.first().map(String::as_str),
                    &entry.description,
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
                "Open Folder",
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
        let scrollbar_track = self.layout.scrollbar_track;

        canvas.fill_stroke_round_rect(
            lib_card,
            scale(10, d) as f32,
            COL_SURFACE_ARGB,
            COL_BORDER_ARGB,
            1.0,
        );

        let header_lbl = format!("WALLPAPERS ({})", self.library.len());
        draw_text(
            hdc,
            self.fonts.micro,
            &header_lbl,
            lib_header,
            COL_TEXT_SECONDARY,
            DT_LEFT | DT_VCENTER | DT_SINGLELINE,
        );
        self.draw_secondary_button(
            hdc,
            canvas,
            lib_refresh_btn,
            "Refresh",
            self.hovered == HitId::RefreshLibBtn,
            self.pressed == HitId::RefreshLibBtn,
            d,
        );

        if self.library.is_empty() {
            draw_text(
                hdc,
                self.fonts.body,
                "No wallpapers downloaded yet.\nPaste a Steam Workshop link above and click Download Wallpaper.",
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
            let (row, _, _, _) = self.row_rects(idx);
            if row.bottom < lib_viewport.top || row.top > lib_viewport.bottom {
                continue;
            }
            visible_entries.push((idx, entry.clone()));
        }

        for (_idx, entry) in &visible_entries {
            self.ensure_row_thumb(entry, thumb_w, thumb_h);
        }

        for (idx, entry) in visible_entries {
            let (row, action_r, folder_r, del_r) = self.row_rects(idx);
            let selected = self.selected_lib_idx == Some(idx);
            let hovered_row = matches!(
                self.hovered,
                HitId::LibRow(i)
                    | HitId::LibRowAction(i)
                    | HitId::LibRowFolder(i)
                    | HitId::LibRowDelete(i) if i == idx
            );

            let bg = if selected {
                COL_SURFACE_SELECTED_ARGB
            } else if hovered_row {
                COL_SURFACE_HOVER_ARGB
            } else {
                COL_SURFACE_ALT_ARGB
            };
            let border = if selected {
                COL_BORDER_FOCUS_ARGB
            } else {
                COL_BORDER_SUBTLE_ARGB
            };
            canvas.fill_stroke_round_rect(row, scale(8, d) as f32, bg, border, 1.0);

            let t_rect = RECT {
                left: row.left + scale(8, d),
                top: row.top + scale(7, d),
                right: row.left + scale(8, d) + thumb_w,
                bottom: row.top + scale(7, d) + thumb_h,
            };
            if let Some(ref path) = entry.preview_file {
                let key = format!("{}|{}x{}", path.display(), thumb_w, thumb_h);
                if let Some(hbmp) = self.thumb_cache.get(&key) {
                    canvas.draw_bitmap_rounded(hbmp, t_rect, scale(6, d) as f32);
                } else {
                    draw_placeholder_thumb(hdc, canvas, t_rect, d, "…", self.fonts.micro);
                }
            } else {
                draw_placeholder_thumb(hdc, canvas, t_rect, d, "No img", self.fonts.micro);
            }

            let tx = t_rect.right + scale(12, d);
            let tr = action_r.left - scale(10, d);
            draw_text(
                hdc,
                self.fonts.body_semi,
                &entry.title,
                RECT {
                    left: tx,
                    top: row.top + scale(11, d),
                    right: tr,
                    bottom: row.top + scale(32, d),
                },
                COL_TEXT_PRIMARY,
                DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX,
            );

            let mut meta_line = format!(
                "{}  •  {}",
                entry.wallpaper_type.to_ascii_uppercase(),
                format_bytes(entry.size_bytes)
            );
            if !entry.item_id.is_empty() {
                meta_line.push_str(&format!("  •  ID {}", entry.item_id));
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
                    top: row.top + scale(34, d),
                    right: tr,
                    bottom: row.top + scale(52, d),
                },
                if entry.is_from_cache {
                    COL_WARNING
                } else {
                    COL_TEXT_SECONDARY
                },
                DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX,
            );
            draw_text(
                hdc,
                self.fonts.micro,
                &entry.folder.to_string_lossy(),
                RECT {
                    left: tx,
                    top: row.top + scale(51, d),
                    right: tr,
                    bottom: row.top + scale(67, d),
                },
                COL_TEXT_MUTED,
                DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX,
            );

            let act_lbl = if !entry.wallpaper_type.eq_ignore_ascii_case("video") {
                "Files"
            } else if entry.is_from_cache {
                "Move"
            } else {
                "Use"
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

        // Slim scrollbar thumb if needed
        let max_s = self.max_scroll_y();
        if max_s > 0 {
            let track = scrollbar_track;
            let track_h = track.bottom - track.top;
            let total_h = track_h + max_s;
            let thumb_h = ((track_h as f32 * track_h as f32 / total_h as f32) as i32)
                .max(scale(26, d))
                .min(track_h);
            let thumb_y = track.top
                + ((self.scroll_y as f32 / max_s as f32) * (track_h - thumb_h) as f32) as i32;
            canvas.fill_round_rect(
                RECT {
                    left: track.left,
                    top: thumb_y,
                    right: track.right,
                    bottom: thumb_y + thumb_h,
                },
                scale(3, d) as f32,
                COL_BORDER_ARGB,
            );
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

unsafe extern "system" fn settings_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_CREATE {
        enable_dark_titlebar(hwnd);
        let cs = &*(lparam as *const CREATESTRUCTW);
        let main_state = &*(cs.lpCreateParams as *const AppState);
        let dpi = main_state.dpi;
        let fonts = FontSet::new(dpi);
        let bg_brush = CreateSolidBrush(COL_BG);
        let input_brush = CreateSolidBrush(COL_INPUT_BG);
        let hinst = GetModuleHandleW(null());
        let edit_cls = to_wide("EDIT");
        let btn_cls = to_wide("BUTTON");
        let static_cls = to_wide("STATIC");

        let mk_label = |text: &str, x: i32, y: i32, w: i32| {
            let h = CreateWindowExW(
                0,
                static_cls.as_ptr(),
                to_wide(text).as_ptr(),
                WS_CHILD | WS_VISIBLE | 0x0080, /* SS_NOPREFIX */
                scale(x, dpi),
                scale(y, dpi),
                scale(w, dpi),
                scale(18, dpi),
                hwnd,
                null_mut(),
                hinst,
                null_mut(),
            );
            SendMessageW(h, 0x0030, fonts.small_semi as WPARAM, 1);
            h
        };
        let mk_plain_label = |text: &str, x: i32, y: i32, w: i32| {
            let h = CreateWindowExW(
                0,
                static_cls.as_ptr(),
                to_wide(text).as_ptr(),
                WS_CHILD | WS_VISIBLE | 0x0080, /* SS_NOPREFIX */
                scale(x, dpi),
                scale(y, dpi),
                scale(w, dpi),
                scale(20, dpi),
                hwnd,
                null_mut(),
                hinst,
                null_mut(),
            );
            SendMessageW(h, 0x0030, fonts.small as WPARAM, 1);
            h
        };
        let mk_btn = |text: &str, id: usize, x: i32, y: i32, w: i32, h: i32| {
            let ctrl = CreateWindowExW(
                0,
                btn_cls.as_ptr(),
                to_wide(text).as_ptr(),
                WS_CHILD | WS_VISIBLE | WS_TABSTOP,
                scale(x, dpi),
                scale(y, dpi),
                scale(w, dpi),
                scale(h, dpi),
                hwnd,
                id as _,
                hinst,
                null_mut(),
            );
            SendMessageW(ctrl, 0x0030, fonts.small as WPARAM, 1);
            try_set_window_theme(ctrl, "DarkMode_Explorer");
            ctrl
        };

        mk_label("Steam account name", 20, 16, 410);
        mk_plain_label(
            "Only enter your password and Steam Guard in Valve's window.",
            20,
            88,
            454,
        );
        mk_plain_label(
            "Steam will close that window after a successful sign-in.",
            20,
            110,
            454,
        );
        let user_str = main_state.cached_account.clone().unwrap_or_default();
        let user_edit = CreateWindowExW(
            0,
            edit_cls.as_ptr(),
            to_wide(&user_str).as_ptr(),
            WS_CHILD | WS_VISIBLE | WS_TABSTOP | ES_AUTOHSCROLL as u32 | 0x00800000,
            scale(20, dpi),
            scale(44, dpi),
            scale(440, dpi),
            scale(28, dpi),
            hwnd,
            IDS_USER_EDIT as _,
            hinst,
            null_mut(),
        );
        SendMessageW(user_edit, 0x0030, fonts.small as WPARAM, 1);
        SetFocus(user_edit);
        mk_btn("Cancel", IDS_CANCEL, 180, 150, 82, 30);
        mk_btn("Continue to Steam", IDS_SIGN_IN, 270, 150, 190, 30);

        let st = Box::new(SettingsState {
            main_hwnd: main_state.hwnd,
            dpi,
            _fonts: fonts,
            bg_brush,
            input_brush,
            user_edit,
        });
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, Box::into_raw(st) as isize);
        return 0;
    }

    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut SettingsState;
    if ptr.is_null() {
        return DefWindowProcW(hwnd, msg, wparam, lparam);
    }
    let st = &mut *ptr;

    match msg {
        WM_ERASEBKGND => {
            let hdc = wparam as HDC;
            let mut rc = RECT {
                left: 0,
                top: 0,
                right: 0,
                bottom: 0,
            };
            GetClientRect(hwnd, &mut rc);
            FillRect(hdc, &rc, st.bg_brush);
            1
        }
        WM_CTLCOLORSTATIC | WM_CTLCOLORBTN => {
            let hdc = wparam as HDC;
            SetTextColor(hdc, COL_TEXT_PRIMARY);
            SetBkColor(hdc, COL_BG);
            st.bg_brush as LRESULT
        }
        WM_CTLCOLOREDIT => {
            let hdc = wparam as HDC;
            SetTextColor(hdc, COL_TEXT_PRIMARY);
            SetBkColor(hdc, COL_INPUT_BG);
            st.input_brush as LRESULT
        }
        WM_COMMAND => {
            let id = wparam & 0xFFFF;
            match id {
                IDS_SIGN_IN => {
                    let main =
                        &mut *(GetWindowLongPtrW(st.main_hwnd, GWLP_USERDATA) as *mut AppState);
                    let name = get_window_text(st.user_edit);
                    if let Some(exe) = &main.steamcmd_path {
                        match launch_interactive_login(exe, &name) {
                            Ok(child) => {
                                main.login = Some(child);
                                main.set_status("Finish signing in with Steam.", StatusTone::Info);
                                windows_sys::Win32::UI::WindowsAndMessaging::SetTimer(
                                    main.hwnd, 3, 1000, None,
                                );
                                DestroyWindow(hwnd);
                            }
                            Err(e) => {
                                MessageBoxW(
                                    hwnd,
                                    to_wide(&e).as_ptr(),
                                    to_wide("Steam").as_ptr(),
                                    MB_ICONWARNING,
                                );
                            }
                        }
                    }
                }
                IDS_CANCEL => {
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
            let main_ptr = GetWindowLongPtrW(st.main_hwnd, GWLP_USERDATA) as *mut AppState;
            if !main_ptr.is_null() {
                if (*main_ptr).login.is_none() {
                    (*main_ptr).pending = None;
                }
                (*main_ptr).settings_hwnd = null_mut();
                EnableWindow((*main_ptr).hwnd, 1);
                SetFocus((*main_ptr).hwnd);
            }
            let _ = st.dpi;
            DeleteObject(st.bg_brush as _);
            DeleteObject(st.input_brush as _);
            drop(Box::from_raw(ptr));
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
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
