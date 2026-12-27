#![windows_subsystem = "windows"]

mod avatar;
mod browse_ui;
mod config;
mod image_util;
mod library;
mod parser;
mod preview;
mod scroll;
mod signin;
mod steam_api;
mod steamcmd;
mod theme;
mod ui;
mod workshop_browse;

use windows_sys::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Controls::{
    InitCommonControlsEx, ICC_STANDARD_CLASSES, INITCOMMONCONTROLSEX,
};
use windows_sys::Win32::UI::HiDpi::{
    SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};

fn main() {
    unsafe {
        // Ensure crisp rendering across mixed-DPI monitors even without manifest
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);

        let icc = INITCOMMONCONTROLSEX {
            dwSize: std::mem::size_of::<INITCOMMONCONTROLSEX>() as u32,
            dwICC: ICC_STANDARD_CLASSES,
        };
        InitCommonControlsEx(&icc);

        let com_hr = CoInitializeEx(std::ptr::null(), COINIT_APARTMENTTHREADED as u32);
        let _gdiplus = image_util::GdiPlusGuard::init();

        let hinst = GetModuleHandleW(std::ptr::null());
        let code = ui::run(hinst);

        drop(_gdiplus);
        if com_hr >= 0 {
            CoUninitialize();
        }
        std::process::exit(code);
    }
}
