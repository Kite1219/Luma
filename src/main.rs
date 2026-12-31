#![windows_subsystem = "windows"]
mod audio;
mod clip;
mod desktop;
mod import;
mod startup;
use clip::*;
use std::{
    cell::RefCell,
    env, fs,
    mem::size_of,
    os::windows::process::CommandExt,
    path::{Path, PathBuf},
    process::{Child, Command},
    ptr::{null, null_mut},
    time::{Duration, Instant},
};
use windows_sys::{
    core::w,
    Win32::{
        Foundation::*,
        Graphics::Gdi::*,
        System::{
            LibraryLoader::GetModuleHandleW,
            Power::*,
            RemoteDesktop::*,
            SystemServices::GUID_CONSOLE_DISPLAY_STATE,
            Threading::{
                CreateMutexW, GetCurrentProcess, SetPriorityClass, BELOW_NORMAL_PRIORITY_CLASS,
                CREATE_NO_WINDOW,
            },
        },
        UI::{HiDpi::*, Shell::*, WindowsAndMessaging::*},
    },
};

const WORKSHOP: u32 = WM_APP + 10;
const REPORT: u32 = WM_APP + 11;
#[repr(C)]
struct CopyData {
    kind: usize,
    size: u32,
    data: *const u16,
}
unsafe fn workshop() {
    let existing = FindWindowW(w!("LumaWorkshopMain"), null());
    if !existing.is_null() {
        if IsIconic(existing) != 0 {
            ShowWindow(existing, SW_RESTORE);
        }
        SetForegroundWindow(existing);
        return;
    }
    let bin = state(|p| p.root.join("tools/LumaWorkshop.exe"));
    if Command::new(bin).spawn().is_err() {
        error("Could not open tools\\LumaWorkshop.exe.")
    }
}
unsafe fn report(ok: bool) {
    let win = FindWindowW(w!("LumaWorkshopMain"), null());
    if !win.is_null() {
        PostMessageW(win, REPORT, ok as usize, 0);
    }
}
unsafe fn apply(h: HWND, b: isize) -> isize {
    if b == 0 || state(|p| p.job.is_some()) {
        return 0;
    }
    let data = &*(b as *const CopyData);
    if data.kind != 0x4c554d41
        || data.size == 0
        || data.size > 65534
        || data.size % 2 != 0
        || data.data.is_null()
    {
        return 0;
    }
    let bytes = std::slice::from_raw_parts(data.data, data.size as usize / 2);
    let Ok(path) = String::from_utf16(bytes) else {
        return 0;
    };
    let Ok(file) = PathBuf::from(path).canonicalize() else {
        return 0;
    };
    let Ok(root) = state(|p| p.root.join("wallpapers")).canonicalize() else {
        return 0;
    };
    if !file.starts_with(root)
        || !file.is_file()
        || !matches!(
            file.extension()
                .and_then(|s| s.to_str())
                .unwrap_or("")
                .to_ascii_lowercase()
                .as_str(),
            "mp4"
                | "mov"
                | "mkv"
                | "gif"
                | "webm"
                | "m4v"
                | "avi"
                | "webp"
                | "png"
                | "jpg"
                | "jpeg"
                | "bmp"
                | "wmv"
                | "flv"
                | "ts"
                | "m2ts"
                | "mpg"
                | "mpeg"
                | "ogv"
                | "html"
                | "htm"
                | "pkg"
                | "json"
        )
    {
        return 0;
    }
    if file
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("json"))
        && !file
            .file_name()
            .is_some_and(|f| f.eq_ignore_ascii_case("scene.json"))
    {
        return 0;
    }
    start_import(h, Some(file), 24);
    state(|p| p.job.is_some() as isize)
}
const DECODE_FAILED: u32 = WM_APP + 4;
const TRAY: u32 = WM_APP + 1;
const MENU: u32 = WM_APP + 2;
const FRAME_COUNT: u32 = WM_APP + 3;
const DISPLAY: windows_sys::core::GUID = GUID_CONSOLE_DISPLAY_STATE;
struct Player {
    root: PathBuf,
    clip: Clip,
    audio: audio::Audio,
    track: audio::Track,
    fit: bool,
    canvas: HWND,
    job: Option<Child>,
    tray: HWND,
    locked: bool,
    battery: bool,
    save_power: bool,
    seconds: u32,
    paused: bool,
    auto: bool,
    slow: bool,
    display_off: bool,
    frames: u32,
    hidden: bool,
    custom: bool,
    next: Instant,
    taskbar: u32,
}
impl Player {
    fn sync_sound(&mut self, restart: bool) {
        let active = self.custom && !self.paused && !self.hidden && !self.slow;
        self.audio.sync(&self.root, active, &self.clip, restart);
    }
}
thread_local! {static PLAYER:RefCell<Option<Player>>=const{RefCell::new(None)};}
fn state<T>(f: impl FnOnce(&mut Player) -> T) -> T {
    PLAYER.with(|s| f(s.borrow_mut().as_mut().unwrap()))
}
fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}
unsafe fn error(s: &str) {
    MessageBoxW(null_mut(), wide(s).as_ptr(), w!("Luma"), MB_ICONWARNING);
}
unsafe fn notify(h: HWND, op: u32) -> bool {
    let mut data = NOTIFYICONDATAW {
        cbSize: size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: h,
        uID: 1,
        uFlags: NIF_ICON | NIF_TIP | NIF_MESSAGE,
        uCallbackMessage: TRAY,
        hIcon: LoadIconW(GetModuleHandleW(null()), 1usize as _),
        ..Default::default()
    };
    let tip = state(|p| {
        if p.job.is_some() {
            "Luma  •  Importing…"
        } else if p.paused {
            "Luma  •  Paused"
        } else if p.locked || p.display_off {
            "Luma  •  Screen paused"
        } else if p.hidden {
            "Luma  •  Desktop covered"
        } else if p.battery && p.save_power {
            "Luma  •  Battery saver"
        } else if p.custom {
            "Luma  •  My loop"
        } else {
            "Luma  •  Moonrise"
        }
    });
    let tip = wide(tip);
    data.szTip[..tip.len()].copy_from_slice(&tip);
    Shell_NotifyIconW(op, &data) != 0
}
unsafe fn menu(h: HWND) {
    let popup = CreatePopupMenu();
    AppendMenuW(popup, 0, 14, w!("Workshop and library…"));
    AppendMenuW(popup, MF_SEPARATOR, 0, null());
    let (paused, auto, custom, loading, available) = state(|p| {
        (
            p.paused,
            p.auto,
            p.custom,
            p.job.is_some(),
            p.root.join("Mine.luma").exists(),
        )
    });
    let check = |yes| if yes { MF_CHECKED } else { 0 };
    let busy = if loading { MF_GRAYED } else { 0 };
    let f = import::Format::screen(24);
    let label = if loading {
        "Preparing wallpaper…".into()
    } else {
        format!("Choose GIF or video  •  {} × {}…", f.width, f.height)
    };
    AppendMenuW(popup, busy, 1, wide(&label).as_ptr());
    let options = CreatePopupMenu();
    AppendMenuW(
        options,
        check(state(|p| p.fit)) | busy,
        17,
        w!("Fit to screen and preserve next import"),
    );
    AppendMenuW(options, busy, 9, w!("Smooth  •  30 fps…"));
    AppendMenuW(options, busy, 7, w!("Eco  •  half resolution, 15 fps…"));
    AppendMenuW(options, MF_SEPARATOR, 0, null());
    for (id, n) in [(10, 15), (11, 30), (12, 60)] {
        AppendMenuW(
            options,
            busy | check(state(|p| p.seconds == n)),
            id,
            wide(&format!("First {n} seconds")).as_ptr(),
        );
    }
    AppendMenuW(
        popup,
        MF_POPUP | busy,
        options as usize,
        w!("Import options"),
    );
    AppendMenuW(popup, MF_SEPARATOR, 0, null());
    AppendMenuW(popup, check(!custom) | busy, 2, w!("Moonrise"));
    if available {
        AppendMenuW(popup, check(custom) | busy, 3, w!("My loop"));
    }
    AppendMenuW(popup, MF_SEPARATOR, 0, null());
    let (track, slow, enabled) = state(|p| (p.track, p.slow, p.audio.enabled));
    let label = match track {
        audio::Track::Missing => w!("Wallpaper audio  •  no track"),
        audio::Track::Silent => w!("Wallpaper audio  •  silent track"),
        audio::Track::Available if slow => w!("Wallpaper audio  •  muted at half speed"),
        audio::Track::Available => w!("Wallpaper audio"),
    };
    AppendMenuW(
        popup,
        check(enabled)
            | if track == audio::Track::Available && !slow {
                0
            } else {
                MF_GRAYED
            },
        16,
        label,
    );
    AppendMenuW(popup, 0, 4, if paused { w!("Resume") } else { w!("Pause") });
    AppendMenuW(
        popup,
        check(state(|p| p.slow)),
        8,
        w!("Half speed  •  lower CPU"),
    );
    AppendMenuW(
        popup,
        check(state(|p| p.save_power)),
        13,
        w!("Save power on battery"),
    );
    AppendMenuW(popup, check(auto), 5, w!("Pause when desktop is covered"));
    let start_with_windows = env::current_exe().is_ok_and(|exe| startup::is_enabled(&exe));
    AppendMenuW(
        popup,
        check(start_with_windows),
        15,
        w!("Start with Windows"),
    );
    AppendMenuW(popup, MF_SEPARATOR, 0, null());
    AppendMenuW(popup, 0, 6, w!("Exit Luma"));
    let mut pt = POINT::default();
    GetCursorPos(&mut pt);
    SetForegroundWindow(h);
    let id = TrackPopupMenu(
        popup,
        TPM_RIGHTBUTTON | TPM_RETURNCMD | TPM_NONOTIFY,
        pt.x,
        pt.y,
        0,
        h,
        null(),
    );
    DestroyMenu(popup);
    PostMessageW(h, WM_NULL, 0, 0);
    if id > 0 {
        PostMessageW(h, WM_COMMAND, id as usize, 0);
    }
}
fn load_auto(root: &Path) -> bool {
    !fs::read_to_string(root.join("pause-on-cover.txt")).is_ok_and(|s| s.trim() == "off")
}
fn save_auto(root: &Path, auto: bool) -> std::io::Result<()> {
    fs::write(
        root.join("pause-on-cover.txt"),
        if auto { "on" } else { "off" },
    )
}
fn load_fit(root: &Path) -> bool {
    fs::read_to_string(root.join("display.txt")).is_ok_and(|s| s.trim().eq_ignore_ascii_case("fit"))
}
fn save_fit(root: &Path, fit: bool) {
    let _ = fs::write(root.join("display.txt"), if fit { "fit" } else { "fill" });
}
fn same_guid(a: &windows_sys::core::GUID, b: &windows_sys::core::GUID) -> bool {
    (a.data1, a.data2, a.data3, a.data4) == (b.data1, b.data2, b.data3, b.data4)
}
fn swap_audio(root: &Path) {
    let track = root.join("Mine.wav");
    let pending = root.join("pending.wav");
    if pending.is_file() {
        if fs::rename(&pending, &track).is_err() {
            let _ = fs::remove_file(&pending);
            let _ = fs::remove_file(&track);
        }
    } else {
        let _ = fs::remove_file(&track);
    }
}
unsafe fn select(h: HWND, custom: bool) {
    let root = state(|p| p.root.clone());
    let Ok(clip) = Clip::open(&root.join(if custom { "Mine.luma" } else { "Moonrise.luma" }))
    else {
        error("Could not read the loop. Choose a GIF or video again.");
        return;
    };
    let canvas = state(|p| {
        p.audio.stop();
        p.audio = audio::Audio::default();
        p.clip = clip;
        p.custom = custom;
        p.track = audio::track(&root, custom);
        p.paused = false;
        p.canvas
    });
    if !canvas.is_null() {
        InvalidateRect(canvas, null(), 0);
    }
    let _ = fs::write(
        root.join("selection.txt"),
        if custom { "mine" } else { "moon" },
    );
    notify(h, NIM_MODIFY);
}
unsafe fn start_import(h: HWND, src: Option<PathBuf>, rate: u32) {
    if state(|p| p.job.is_some()) {
        return;
    }
    let mut cmd = Command::new(env::current_exe().unwrap());
    cmd.creation_flags(CREATE_NO_WINDOW)
        .arg("--prepare")
        .arg(rate.to_string())
        .arg(state(|p| p.seconds.to_string()));
    if state(|p| p.fit) {
        cmd.arg("--fit");
    }
    if let Some(path) = src {
        cmd.arg(path);
    }
    match cmd.spawn() {
        Ok(job) => state(|p| p.job = Some(job)),
        Err(_) => error("Could not start the importer."),
    }
    notify(h, NIM_MODIFY);
}
unsafe fn tick(h: HWND) {
    let result = state(|p| p.job.as_mut().and_then(|c| c.try_wait().transpose()));
    if let Some(result) = result {
        let root = state(|p| {
            p.job = None;
            p.root.clone()
        });
        notify(h, NIM_MODIFY);
        let prepared = result.as_ref().is_ok_and(|s| s.success());
        let installed =
            prepared && fs::rename(root.join("pending.luma"), root.join("Mine.luma")).is_ok();
        if prepared && !installed {
            let _ = fs::remove_file(root.join("pending.luma"));
        }
        if installed {
            let _ = fs::remove_file(root.join("pending.err"));
            state(|p| {
                p.audio.stop();
                p.audio = audio::Audio::default();
            });
            swap_audio(&root);
        } else {
            let _ = fs::remove_file(root.join("pending.wav"));
        }
        report(installed);
        if installed {
            select(h, true);
        } else if matches!(&result,Ok(status) if status.code()==Some(3)) {
            error("This loop exceeds the 256 MiB cache limit. Try a shorter duration or Eco. Your previous wallpaper is unchanged.");
        } else if !matches!(result,Ok(status) if status.code()==Some(2)) {
            let detail = fs::read_to_string(root.join("pending.err"))
                .ok()
                .map(|s| import::sanitize_error(&s, 320))
                .filter(|s| !s.is_empty());
            let msg = match detail {
                Some(reason) => format!("Import failed: {reason}\n\nYour previous wallpaper is unchanged."),
                None => "Import failed. Check media format and renderer support.\n\nYour previous wallpaper is unchanged.".to_string(),
            };
            error(&msg);
        }
    }
    let battery = on_battery();
    state(|p| p.battery = battery);
    let hidden = state(|p| p.display_off || p.locked) || (state(|p| p.auto) && desktop::covered());
    if state(|p| {
        let changed = p.hidden != hidden;
        p.hidden = hidden;
        p.sync_sound(false);
        if (hidden || p.paused) && p.clip.has_buffers() {
            p.clip.release();
        }
        if changed {
            p.next = Instant::now();
        }
        changed
    }) {
        if hidden {
            KillTimer(h, 1);
        } else {
            let c = state(|p| p.canvas);
            if !c.is_null() {
                InvalidateRect(c, null(), 0);
            }
            SetTimer(h, 1, 20, None);
        }
        notify(h, NIM_MODIFY);
    }
    let canvas = state(|p| p.canvas);
    // Recover a stalled frame timer without waking paused or hidden playback.
    if state(|p| !p.hidden && !p.paused && p.next.elapsed().as_secs() >= 1) {
        state(|p| p.next = Instant::now());
        SetTimer(h, 1, 20, None);
    }
    if IsWindow(canvas) == 0 {
        let new = desktop::attach();
        state(|p| p.canvas = new);
    }
}
unsafe fn frame(h: HWND) {
    let now = Instant::now();
    let (canvas, failed, delay) = state(|p| {
        if p.paused || p.hidden || p.canvas.is_null() {
            p.next = now;
            return (null_mut(), false, 500);
        }
        let (stride, step) = timing(p.clip.fps, p.slow, p.battery && p.save_power);
        let mut changed = false;
        let mut wrapped = false;
        let mut failed = false;
        for _ in 0..stride {
            match p.clip.advance() {
                Ok(draw) => {
                    if p.clip.tick == 0 {
                        wrapped = true;
                    }
                    changed |= draw;
                    p.frames = p.frames.wrapping_add(1);
                }
                Err(_) => {
                    failed = true;
                    p.paused = true;
                    break;
                }
            }
        }
        if wrapped && !failed {
            p.sync_sound(true);
        }
        p.next += step;
        if p.next <= now {
            p.next = now + step;
        }
        (
            if changed { p.canvas } else { null_mut() },
            failed,
            p.next
                .saturating_duration_since(Instant::now())
                .as_millis()
                .clamp(10, 300) as u32,
        )
    });
    if !canvas.is_null() {
        InvalidateRect(canvas, null(), 0);
    }
    if !state(|p| p.hidden) {
        SetTimer(h, 1, delay, None);
    }
    if failed {
        notify(h, NIM_MODIFY);
        error("Playback stopped because the loop is damaged. Choose another loop.");
    }
}
unsafe extern "system" fn controller(h: HWND, m: u32, a: usize, b: isize) -> isize {
    match m {
        TRAY if b as u32 == WM_RBUTTONUP || b as u32 == WM_LBUTTONUP => {
            menu(h);
        }
        WORKSHOP => workshop(),
        WM_COPYDATA => return apply(h, b),
        MENU => menu(h),
        DECODE_FAILED => {
            notify(h, NIM_MODIFY);
            error("This loop is damaged. Select Moonrise or import another file.");
        }
        WM_WTSSESSION_CHANGE if matches!(a as u32, WTS_SESSION_LOCK | WTS_SESSION_UNLOCK) => {
            state(|p| p.locked = a as u32 == WTS_SESSION_LOCK);
            tick(h);
        }
        FRAME_COUNT => return state(|p| p.frames as isize),
        WM_POWERBROADCAST if a as u32 == PBT_POWERSETTINGCHANGE && b != 0 => {
            let setting = &*(b as *const POWERBROADCAST_SETTING);
            if same_guid(&setting.PowerSetting, &DISPLAY) && setting.DataLength == 4 {
                state(|p| p.display_off = setting.Data[0] == 0);
                tick(h);
            }
            return 1;
        }
        WM_COMMAND => match a {
            14 => workshop(),
            1 | 7 | 9 => start_import(
                h,
                None,
                match a {
                    7 => 15,
                    9 => 30,
                    _ => 24,
                },
            ),
            10..=12 => state(|p| p.seconds = [15, 30, 60][a - 10]),
            13 => {
                state(|p| p.save_power = !p.save_power);
                notify(h, NIM_MODIFY);
            }
            2 | 3 => select(h, a == 3),
            4 => {
                state(|p| {
                    p.paused = !p.paused;
                    p.sync_sound(false);
                });
                notify(h, NIM_MODIFY);
            }
            5 => {
                if state(|p| {
                    p.auto = !p.auto;
                    save_auto(&p.root, p.auto)
                })
                .is_err()
                {
                    error("Luma couldn't save the pause setting. It will apply for this session only.");
                }
                tick(h);
            }
            8 => state(|p| {
                p.slow = !p.slow;
                p.sync_sound(false);
            }),
            16 => {
                let failed = state(|p| {
                    if p.track != audio::Track::Available || p.slow {
                        return false;
                    }
                    let enable = !p.audio.enabled;
                    p.audio.enabled = enable;
                    p.sync_sound(false);
                    enable && !p.audio.enabled
                });
                if failed {
                    error("Windows couldn't play the wallpaper audio. Check your output device or reimport the video.");
                }
            }
            17 => {
                let (canvas, root, fit) = state(|p| {
                    p.fit = !p.fit;
                    (p.canvas, p.root.clone(), p.fit)
                });
                save_fit(&root, fit);
                if !canvas.is_null() {
                    InvalidateRect(canvas, null(), 0);
                }
            }
            15 => {
                if let Ok(exe) = env::current_exe() {
                    let next = !startup::is_enabled(&exe);
                    if !startup::set_enabled(&exe, next) {
                        error("Could not update the Windows startup setting.");
                    }
                }
            }
            6 => {
                DestroyWindow(h);
            }
            _ => (),
        },
        WM_DISPLAYCHANGE => {
            let c = state(|p| p.canvas);
            if !c.is_null() {
                desktop::position(c);
                InvalidateRect(c, null(), 0);
            }
        }
        WM_TIMER if a == 1 => frame(h),
        WM_TIMER => tick(h),
        WM_DESTROY => {
            let win = FindWindowW(w!("LumaWorkshopMain"), null());
            if !win.is_null() {
                PostMessageW(win, WM_CLOSE, 0, 0);
            }
            let (job, root) = state(|p| {
                p.audio.stop();
                (p.job.take(), p.root.clone())
            });
            if let Some(mut job) = job {
                if matches!(job.try_wait(), Ok(None)) {
                    let _ = job.kill();
                    let _ = job.wait();
                }
                let _ = fs::remove_file(root.join("pending.luma"));
                let _ = fs::remove_file(root.join("pending.wav"));
            }
            WTSUnRegisterSessionNotification(h);
            notify(h, NIM_DELETE);
            let c = state(|p| p.canvas);
            if !c.is_null() {
                DestroyWindow(c);
            }
            PostQuitMessage(0);
        }
        _ if m >= 0xc000
            && PLAYER.with(|s| s.borrow().as_ref().is_some_and(|p| p.taskbar == m)) =>
        {
            notify(h, NIM_ADD);
            tick(h);
        }
        _ => return DefWindowProcW(h, m, a, b),
    }
    0
}
fn main() {
    unsafe {
        SetPriorityClass(GetCurrentProcess(), BELOW_NORMAL_PRIORITY_CLASS);
        SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let root = env::current_exe().unwrap().parent().unwrap().to_path_buf();
        let mut args = env::args_os().skip(1);
        let arg = args.next();
        if arg.as_deref() == Some(std::ffi::OsStr::new("--prepare")) {
            let rate = match args.next().and_then(|v| v.to_str()?.parse::<u32>().ok()) {
                Some(n @ (15 | 24 | 30)) => n,
                _ => std::process::exit(1),
            };
            let seconds = match args.next().and_then(|v| v.to_str()?.parse::<u32>().ok()) {
                Some(n @ (15 | 30 | 60)) => n,
                _ => std::process::exit(1),
            };
            let guard = CreateMutexW(null(), 0, w!("Local\\Luma.Preparing"));
            if guard.is_null() || GetLastError() == ERROR_ALREADY_EXISTS {
                std::process::exit(1)
            }
            let mut args = args.peekable();
            let fit = args.peek().is_some_and(|s| s == "--fit");
            if fit {
                args.next();
            }
            let Some(path) = args
                .next()
                .map(PathBuf::from)
                .or_else(|| import::pick(seconds))
            else {
                std::process::exit(2)
            };
            let err_file = root.join("pending.err");
            let _ = fs::remove_file(&err_file);
            let dest = root.join("pending.luma");
            if let Err(e) = import::encode(&root, &path, rate, seconds, &dest, fit) {
                let _ = fs::remove_file(dest);
                let _ = fs::remove_file(root.join("pending.wav"));
                let msg = if e.kind() == std::io::ErrorKind::FileTooLarge {
                    "This loop exceeds the 256 MiB cache limit. Try a shorter duration or Eco."
                        .to_string()
                } else {
                    import::sanitize_error(&e.to_string(), 360)
                };
                let _ = fs::write(&err_file, &msg);
                eprintln!("{msg}");
                std::process::exit(if e.kind() == std::io::ErrorKind::FileTooLarge {
                    3
                } else {
                    1
                })
            }
            return;
        }
        let mutex = CreateMutexW(null(), 0, w!("Local\\LumaWallpaper.Player.1"));
        if mutex.is_null() {
            return;
        }
        if GetLastError() == ERROR_ALREADY_EXISTS {
            let existing = FindWindowW(w!("LumaTray"), null());
            if !existing.is_null() {
                if arg.is_none() {
                    PostMessageW(existing, WORKSHOP, 0, 0);
                }
            }
            return;
        }
        let instance = GetModuleHandleW(null());
        for (name, proc) in [
            (
                w!("LumaTray"),
                controller as unsafe extern "system" fn(_, _, _, _) -> _,
            ),
            (w!("LumaCanvas"), desktop::paint),
        ] {
            let class = WNDCLASSW {
                lpszClassName: name,
                hInstance: instance,
                lpfnWndProc: Some(proc),
                ..Default::default()
            };
            if RegisterClassW(&class) == 0 {
                error("Could not register Luma.");
                return;
            }
        }
        let custom = fs::read_to_string(root.join("selection.txt")).is_ok_and(|s| s == "mine");
        let mine = if custom {
            Clip::open(&root.join("Mine.luma")).ok()
        } else {
            None
        };
        let custom = mine.is_some();
        let Some(clip) = mine.or_else(|| Clip::open(&root.join("Moonrise.luma")).ok()) else {
            error("Keep Moonrise.luma next to Luma.exe.");
            return;
        };
        let taskbar = RegisterWindowMessageW(w!("TaskbarCreated"));
        let fit = load_fit(&root);
        let auto = load_auto(&root);
        let track = audio::track(&root, custom);
        PLAYER.with(|s| {
            s.replace(Some(Player {
                root,
                audio: audio::Audio::default(),
                fit,
                clip,
                canvas: null_mut(),
                paused: false,
                auto,
                track,
                slow: false,
                display_off: false,
                frames: 0,
                hidden: false,
                job: None,
                tray: null_mut(),
                locked: false,
                battery: on_battery(),
                save_power: true,
                seconds: 15,
                custom,
                next: Instant::now(),
                taskbar,
            }))
        });
        let h = CreateWindowExW(
            WS_EX_TOOLWINDOW,
            w!("LumaTray"),
            w!("Luma"),
            WS_POPUP,
            0,
            0,
            0,
            0,
            null_mut(),
            null_mut(),
            instance,
            null(),
        );
        state(|p| p.tray = h);
        let canvas = desktop::attach();
        if h.is_null() || canvas.is_null() {
            error("Luma needs the Windows 11 raised desktop with Explorer running.");
            return;
        }
        state(|p| p.canvas = canvas);
        if !notify(h, NIM_ADD) {
            error("Could not add Luma to the notification area.");
            return;
        }
        match arg {
            None => {
                PostMessageW(h, WORKSHOP, 0, 0);
            }
            Some(a) if a == "--tray" => (),
            Some(a) => start_import(h, Some(a.into()), 24),
        }
        let power = RegisterPowerSettingNotification(h, &DISPLAY, DEVICE_NOTIFY_WINDOW_HANDLE);
        WTSRegisterSessionNotification(h, NOTIFY_FOR_THIS_SESSION);
        SetTimer(h, 1, 67, None);
        tick(h);
        SetTimer(h, 2, 500, None);
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        if power != 0 {
            UnregisterPowerSettingNotification(power);
        }
    }
}

unsafe fn on_battery() -> bool {
    let mut p = SYSTEM_POWER_STATUS::default();
    GetSystemPowerStatus(&mut p) != 0 && p.ACLineStatus == 0
}
fn timing(fps: u32, slow: bool, battery: bool) -> (u32, Duration) {
    let stride = if battery && !slow { 2 } else { 1 };
    (
        stride,
        Duration::from_secs_f64(if slow || battery { 2. } else { 1. } / fps as f64),
    )
}
#[test]
fn battery_preserves_time() {
    let (skip, d) = timing(24, false, true);
    assert_eq!(skip, 2);
    assert_eq!(d, Duration::from_secs_f64(1. / 12.));
    assert_eq!(timing(24, true, true), (1, d));
}
#[test]
fn fit_persists_and_swap_audio_replaces_or_clears() {
    let root = env::temp_dir().join(format!(
        "luma-main-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir_all(&root).unwrap();
    assert!(load_auto(&root));
    save_auto(&root, false).unwrap();
    assert!(!load_auto(&root));
    save_auto(&root, true).unwrap();
    assert!(load_auto(&root));
    assert!(!load_fit(&root));
    save_fit(&root, true);
    assert!(load_fit(&root));
    save_fit(&root, false);
    assert!(!load_fit(&root));

    fs::write(root.join("Mine.wav"), b"old").unwrap();
    fs::write(root.join("pending.wav"), b"new").unwrap();
    swap_audio(&root);
    assert_eq!(fs::read(root.join("Mine.wav")).unwrap(), b"new");
    assert!(!root.join("pending.wav").exists());

    // Switching to an audio-less wallpaper clears stale Mine.wav.
    swap_audio(&root);
    assert!(!root.join("Mine.wav").exists());
    let _ = fs::remove_dir_all(&root);
}
#[test]
fn same_guid_checks_all_fields() {
    let mut other = DISPLAY;
    other.data4[7] ^= 1;
    assert!(same_guid(&DISPLAY, &DISPLAY));
    assert!(!same_guid(&DISPLAY, &other));
}
