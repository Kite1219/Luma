use super::*;
use raw_window_handle::{
    HandleError, HasWindowHandle, RawWindowHandle, Win32WindowHandle, WindowHandle,
};
use std::{
    borrow::Cow,
    cell::Cell,
    fs::File,
    io::Read,
    num::NonZeroIsize,
    path::{Path, PathBuf},
    rc::Rc,
    sync::{
        atomic::{AtomicU64, AtomicUsize, Ordering},
        Mutex,
    },
    time::{Instant, SystemTime, UNIX_EPOCH},
};
use webview2_com::{
    CapturePreviewCompletedHandler,
    Microsoft::Web::WebView2::Win32::{
        ICoreWebView2Settings4, ICoreWebView2_8, COREWEBVIEW2_CAPTURE_PREVIEW_IMAGE_FORMAT_JPEG,
    },
};
use windows::{
    core::Interface,
    Win32::{
        System::Com::{STREAM_SEEK_END, STREAM_SEEK_SET},
        UI::Shell::SHCreateMemStream,
    },
};
use windows_sys::Win32::{
    Foundation::{CloseHandle, RECT, WAIT_OBJECT_0},
    System::{
        JobObjects::{
            AssignProcessToJobObject, CreateJobObjectW, JobObjectExtendedLimitInformation,
            SetInformationJobObject, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
            JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
        },
        Threading::{
            GetCurrentProcess, OpenProcess, TerminateProcess, WaitForSingleObject,
            PROCESS_SYNCHRONIZE, PROCESS_TERMINATE,
        },
    },
};
use wry::{
    http::Method, NewWindowResponse, PageLoadEvent, PermissionResponse, WebContext, WebViewBuilder,
    WebViewBuilderExtWindows, WebViewExtWindows,
};

const MAX_ASSET_BYTES: usize = 64 * 1024 * 1024;
const MAX_SESSION_BYTES: usize = 256 * 1024 * 1024;
const CSP: &str = "default-src 'none'; script-src 'self' 'unsafe-inline'; style-src 'self' 'unsafe-inline'; img-src 'self' data: blob:; media-src 'self' blob: data:; font-src 'self' data:; connect-src 'self'; base-uri 'none'; form-action 'none'; frame-src 'none'; object-src 'none'; worker-src 'none'";
const ORIGIN_ROOT: &str = "http://luma.localhost/";

static PROFILE_SEQ: AtomicU64 = AtomicU64::new(0);
static ACTIVE_WEB: Mutex<Option<ActiveWeb>> = Mutex::new(None);
static JOB_READY: Mutex<Option<bool>> = Mutex::new(None);

struct ActiveWeb {
    browser_pid: Option<u32>,
    profile_dir: PathBuf,
}

struct Window(HWND);
impl HasWindowHandle for Window {
    fn window_handle(&self) -> std::result::Result<WindowHandle<'_>, HandleError> {
        let win = Win32WindowHandle::new(
            NonZeroIsize::new(self.0 as isize).ok_or(HandleError::Unavailable)?,
        );
        Ok(unsafe { WindowHandle::borrow_raw(RawWindowHandle::Win32(win)) })
    }
}

struct TempProfile(PathBuf);
impl TempProfile {
    fn create() -> Result<Self> {
        let base = std::env::temp_dir();
        let pid = std::process::id();
        for _ in 0..16 {
            let seq = PROFILE_SEQ.fetch_add(1, Ordering::Relaxed);
            let nanos = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0);
            let dir = base.join(format!("luma-web-{pid}-{nanos:x}-{seq}"));
            match std::fs::create_dir(&dir) {
                Ok(()) => return Ok(Self(dir)),
                Err(err) if err.kind() == ErrorKind::AlreadyExists => continue,
                Err(err) => return Err(err.into()),
            }
        }
        Err("Could not allocate temporary WebView2 profile directory".into())
    }
}
impl Drop for TempProfile {
    fn drop(&mut self) {
        remove_dir_retry(&self.0);
    }
}

fn remove_dir_retry(dir: &Path) {
    for attempt in 0..15 {
        match std::fs::remove_dir_all(dir) {
            Ok(()) => return,
            Err(err) if err.kind() == ErrorKind::NotFound => return,
            Err(_) if attempt + 1 < 15 => std::thread::sleep(Duration::from_millis(100)),
            Err(err) => {
                eprintln!(
                    "Warning: could not remove temporary WebView2 profile {}: {err}",
                    dir.display()
                );
                return;
            }
        }
    }
}

fn enable_kill_on_close_job() {
    let mut state = match JOB_READY.lock() {
        Ok(guard) => guard,
        Err(poison) => poison.into_inner(),
    };
    if state.is_some() {
        return;
    }
    let ok = unsafe {
        let job = CreateJobObjectW(null(), null());
        if job.is_null() {
            eprintln!("Warning: could not create Job Object for WebView2 containment");
            false
        } else {
            let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
            info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            let set_ok = SetInformationJobObject(
                job,
                JobObjectExtendedLimitInformation,
                (&info as *const JOBOBJECT_EXTENDED_LIMIT_INFORMATION).cast(),
                std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            );
            let assign_ok = if set_ok != 0 {
                AssignProcessToJobObject(job, GetCurrentProcess())
            } else {
                0
            };
            if set_ok == 0 || assign_ok == 0 {
                let err = windows_sys::Win32::Foundation::GetLastError();
                CloseHandle(job);
                eprintln!(
                    "Warning: could not attach WebView2 kill-on-close Job Object (Win32 error {err})"
                );
                false
            } else {
                // Intentionally keep handle open for process lifetime so the OS kills
                // any remaining msedgewebview2.exe descendants on any exit or hard kill.
                true
            }
        }
    };
    *state = Some(ok);
}

fn wait_for_browser_exit(pid: Option<u32>, timeout: Duration, force_immediate: bool) {
    let Some(pid) = pid else { return };
    unsafe {
        let access = PROCESS_SYNCHRONIZE | PROCESS_TERMINATE;
        let proc_handle = OpenProcess(access, 0, pid);
        if proc_handle.is_null() {
            return;
        }
        if force_immediate {
            TerminateProcess(proc_handle, 2);
            WaitForSingleObject(proc_handle, 1000);
        } else {
            let ms = timeout.as_millis().min(u32::MAX as u128) as u32;
            if WaitForSingleObject(proc_handle, ms) != WAIT_OBJECT_0 {
                TerminateProcess(proc_handle, 2);
                WaitForSingleObject(proc_handle, 1000);
            }
        }
        CloseHandle(proc_handle);
    }
}

pub fn abort_active() {
    let active = ACTIVE_WEB
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .take();
    if let Some(state) = active {
        wait_for_browser_exit(state.browser_pid, Duration::from_secs(1), true);
        remove_dir_retry(&state.profile_dir);
    }
}

fn is_allowed_navigation(url: &str) -> bool {
    url == "about:blank" || is_entry_url(url)
}

fn is_entry_url(url: &str) -> bool {
    match url.strip_prefix(ORIGIN_ROOT) {
        Some("") => true,
        Some(rest) => rest.starts_with('?') || rest.starts_with('#'),
        None => false,
    }
}

fn is_allowed_request_host(uri: &wry::http::Uri) -> bool {
    let host_ok = match (uri.scheme_str(), uri.host()) {
        (Some("luma"), Some(h)) => h.eq_ignore_ascii_case("localhost"),
        (Some("http") | None, Some(h)) => h.eq_ignore_ascii_case("luma.localhost"),
        (None, None) => true,
        _ => false,
    };
    host_ok && uri.port_u16().is_none()
}

fn content_type_for(file: &Path) -> String {
    let mime = mime_guess::from_path(file)
        .first_or_octet_stream()
        .to_string();
    match mime.as_str() {
        "text/html"
        | "text/css"
        | "text/plain"
        | "text/javascript"
        | "application/javascript"
        | "application/json"
        | "image/svg+xml" => format!("{mime}; charset=utf-8"),
        _ => mime,
    }
}

fn read_bounded(file: &Path, budget: &AtomicUsize) -> Option<(String, Vec<u8>)> {
    let opened = File::open(file).ok()?;
    let meta = opened.metadata().ok()?;
    if !meta.is_file() || meta.len() > MAX_ASSET_BYTES as u64 {
        return None;
    }
    let mut data = Vec::with_capacity((meta.len() as usize).min(64 * 1024));
    opened
        .take((MAX_ASSET_BYTES + 1) as u64)
        .read_to_end(&mut data)
        .ok()?;
    if data.len() > MAX_ASSET_BYTES {
        return None;
    }
    // Atomically reserve from the session asset budget.
    loop {
        let used = budget.load(Ordering::Relaxed);
        let next = used.checked_add(data.len())?;
        if next > MAX_SESSION_BYTES {
            return None;
        }
        if budget
            .compare_exchange_weak(used, next, Ordering::Relaxed, Ordering::Relaxed)
            .is_ok()
        {
            break;
        }
    }
    Some((content_type_for(file), data))
}

fn resolve_resource(root: &Path, relative: &str) -> Option<PathBuf> {
    if relative.is_empty() || relative.len() > 4096 {
        return None;
    }
    let decoded = percent_encoding::percent_decode_str(relative)
        .decode_utf8()
        .ok()?;
    if decoded.is_empty()
        || decoded.contains(['\\', ':', '\0'])
        || decoded.chars().any(|c| c.is_control())
        || decoded
            .split('/')
            .any(|p| p == ".." || (p != "." && p.starts_with('.')))
    {
        return None;
    }
    let file = root.join(&*decoded).canonicalize().ok()?;
    if !file.starts_with(root) || !file.is_file() {
        return None;
    }
    Some(file)
}

fn resource(root: &Path, relative: &str, budget: &AtomicUsize) -> Option<(String, Vec<u8>)> {
    let file = resolve_resource(root, relative)?;
    read_bounded(&file, budget)
}

fn build_response(
    status: u16,
    content_type: Option<&str>,
    body: Vec<u8>,
) -> wry::http::Response<Cow<'static, [u8]>> {
    let mut builder = wry::http::Response::builder()
        .status(status)
        .header("Content-Security-Policy", CSP)
        .header("X-Content-Type-Options", "nosniff")
        .header("Cache-Control", "no-store");
    if let Some(ct) = content_type {
        builder = builder.header("Content-Type", ct);
    }
    builder.body(Cow::Owned(body)).unwrap_or_else(|_| {
        wry::http::Response::builder()
            .status(500)
            .body(Cow::Borrowed(&[][..]))
            .expect("static 500 response")
    })
}

unsafe fn pump() {
    let mut msg = MSG::default();
    while PeekMessageW(&mut msg, null_mut(), 0, 0, PM_REMOVE) != 0 {
        TranslateMessage(&msg);
        DispatchMessageW(&msg);
    }
    std::thread::sleep(Duration::from_millis(2));
}

pub unsafe fn capture(hwnd: HWND, path: &Path, job: &Job) -> Result<()> {
    let root = path.parent().ok_or("Missing web folder")?.to_owned();
    let entry_path = path.to_owned();
    enable_kill_on_close_job();
    let profile = TempProfile::create()?;
    let profile_dir = profile.0.clone();
    *ACTIVE_WEB.lock().unwrap_or_else(|p| p.into_inner()) = Some(ActiveWeb {
        browser_pid: None,
        profile_dir: profile_dir.clone(),
    });
    let mut context = WebContext::new(Some(profile_dir.clone()));
    let loaded = Rc::new(Cell::new(false));
    let ready = loaded.clone();
    let budget = std::sync::Arc::new(AtomicUsize::new(0));
    let window = Window(hwnd);
    let view = WebViewBuilder::new_with_web_context(&mut context)
        .with_bounds(wry::Rect {
            position: wry::dpi::PhysicalPosition::new(0, 0).into(),
            size: wry::dpi::PhysicalSize::new(job.w, job.h).into(),
        })
        .with_incognito(true)
        .with_devtools(false)
        .with_default_context_menus(false)
        .with_browser_accelerator_keys(false)
        .with_additional_browser_args("--disable-background-networking --disable-renderer-backgrounding --disable-background-timer-throttling --disable-backgrounding-occluded-windows --mute-audio --disk-cache-size=1048576 --disable-extensions --disable-sync --disable-component-update --disable-default-apps --no-first-run --disable-breakpad --disable-gpu-shader-disk-cache")
        .with_permission_handler(|_| PermissionResponse::Deny)
        .with_download_started_handler(|_, _| false)
        .with_new_window_req_handler(|_, _| NewWindowResponse::Deny)
        .with_navigation_handler(|url| is_allowed_navigation(&url))
        .with_custom_protocol("luma".into(), move |_, req| {
            let method = req.method();
            if method != Method::GET && method != Method::HEAD {
                return build_response(405, None, Vec::new());
            }
            if !is_allowed_request_host(req.uri()) {
                return build_response(403, None, Vec::new());
            }
            let relative = req.uri().path().trim_start_matches('/');
            let found = if relative.is_empty() {
                read_bounded(&entry_path, &budget)
            } else {
                resource(&root, relative, &budget)
            };
            match found {
                Some((mime, data)) => {
                    let body = if method == Method::HEAD {
                        Vec::new()
                    } else {
                        data
                    };
                    build_response(200, Some(&mime), body)
                }
                None => build_response(404, None, Vec::new()),
            }
        })
        .with_on_page_load_handler(move |event, url| {
            if matches!(event, PageLoadEvent::Finished) && is_entry_url(&url) {
                ready.set(true);
            }
        })
        .build_as_child(&window)?;
    let core = view.webview();
    let mut browser_pid = 0u32;
    let browser_pid = if core.BrowserProcessId(&mut browser_pid).is_ok() && browser_pid != 0 {
        Some(browser_pid)
    } else {
        None
    };
    if let Some(active) = ACTIVE_WEB
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .as_mut()
    {
        active.browser_pid = browser_pid;
    }
    let result = (|| -> Result<()> {
        let settings = core.Settings()?;
        settings.SetIsScriptEnabled(true)?;
        settings.SetAreDefaultScriptDialogsEnabled(false)?;
        settings.SetIsStatusBarEnabled(false)?;
        settings.SetIsWebMessageEnabled(false)?;
        settings.SetIsZoomControlEnabled(false)?;
        if let Ok(settings4) = settings.cast::<ICoreWebView2Settings4>() {
            let _ = settings4.SetIsGeneralAutofillEnabled(false);
            let _ = settings4.SetIsPasswordAutosaveEnabled(false);
        }
        core.cast::<ICoreWebView2_8>()?.SetIsMuted(true)?;
        ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        let mut rect = RECT::default();
        if GetClientRect(hwnd, &mut rect) != 0 {
            let (cw, ch) = ((rect.right - rect.left) as u32, (rect.bottom - rect.top) as u32);
            if cw < job.w || ch < job.h {
                return Err(format!(
                    "Web render surface was clamped by Windows to {cw}x{ch} (requested {}x{})",
                    job.w, job.h
                )
                .into());
            }
        }
        view.load_url(ORIGIN_ROOT)?;
        let start = Instant::now();
        while !loaded.get() {
            if start.elapsed() > Duration::from_secs(12) {
                return Err("Web project did not load".into());
            }
            pump();
        }
        let warm = Instant::now();
        while warm.elapsed() < Duration::from_millis(500) {
            pump();
        }
        let mut output = std::io::stdout().lock();
        let start = Instant::now();
        let total = job.rate * job.seconds;
        let mut idx = 0;
        while idx < total {
            while start.elapsed().as_secs_f64() < (idx as f64 / job.rate as f64) {
                pump();
            }
            let stream = SHCreateMemStream(None).ok_or("No capture buffer")?;
            let copy = stream.clone();
            let web = core.clone();
            CapturePreviewCompletedHandler::wait_for_async_operation(
                Box::new(move |handler| {
                    web.CapturePreview(
                        COREWEBVIEW2_CAPTURE_PREVIEW_IMAGE_FORMAT_JPEG,
                        &copy,
                        &handler,
                    )
                    .map_err(webview2_com::Error::WindowsError)
                }),
                Box::new(|result| result),
            )?;
            let mut length = 0;
            stream.Seek(0, STREAM_SEEK_END, Some(&mut length))?;
            stream.Seek(0, STREAM_SEEK_SET, None)?;
            if length == 0 || length > 32 * 1024 * 1024 {
                return Err("Invalid capture".into());
            }
            let mut bytes = vec![0u8; length as usize];
            let mut read = 0;
            stream
                .Read(bytes.as_mut_ptr().cast(), length as u32, Some(&mut read))
                .ok()?;
            if read as u64 != length {
                return Err("Truncated capture".into());
            }
            let until = ((start.elapsed().as_secs_f64() * job.rate as f64).round() as u32)
                .max(idx + 1)
                .min(total);
            while idx < until {
                write_output(&mut output, &bytes)?;
                idx += 1;
            }
        }
        output.flush()?;
        Ok(())
    })();
    drop(core);
    drop(view);
    drop(context);
    wait_for_browser_exit(browser_pid, Duration::from_secs(3), false);
    *ACTIVE_WEB.lock().unwrap_or_else(|p| p.into_inner()) = None;
    drop(profile);
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn navigation_and_host_checks_contain_origin() {
        assert!(is_allowed_navigation("about:blank"));
        assert!(is_allowed_navigation("http://luma.localhost/"));
        assert!(is_allowed_navigation("http://luma.localhost/?v=1"));
        assert!(is_allowed_navigation("http://luma.localhost/#scene"));
        assert!(!is_allowed_navigation("http://luma.localhost/other.html"));
        assert!(!is_allowed_navigation("http://luma.localhost.evil.com/"));
        assert!(!is_allowed_navigation("https://example.com/"));
        assert!(!is_allowed_navigation("file:///C:/Windows/win.ini"));
        assert!(!is_allowed_navigation("javascript:alert(1)"));
        assert!(!is_allowed_navigation("data:text/html,hi"));
        assert!(is_entry_url("http://luma.localhost/"));
        assert!(is_entry_url("http://luma.localhost/#boot"));
        assert!(!is_entry_url("http://luma.localhost.evil/"));
        let wry_uri: wry::http::Uri = "luma://localhost/app.js".parse().unwrap();
        let ok_uri: wry::http::Uri = "http://luma.localhost/app.js".parse().unwrap();
        let bad_wry_host: wry::http::Uri = "luma://evil.example/app.js".parse().unwrap();
        let bad_host: wry::http::Uri = "http://evil.example/app.js".parse().unwrap();
        let bad_port: wry::http::Uri = "luma://localhost:9999/app.js".parse().unwrap();
        assert!(is_allowed_request_host(&wry_uri));
        assert!(is_allowed_request_host(&ok_uri));
        assert!(!is_allowed_request_host(&bad_wry_host));
        assert!(!is_allowed_request_host(&bad_host));
        assert!(!is_allowed_request_host(&bad_port));
    }

    #[test]
    fn resource_blocks_traversal_and_dotfiles_and_serves_unicode() {
        let base = std::env::temp_dir().join(format!("luma-web-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let root = base.join("wall");
        let sub = root.join("素材");
        std::fs::create_dir_all(&sub).unwrap();
        let outside = base.join("secret.txt");
        std::fs::write(&outside, b"nope").unwrap();
        std::fs::write(root.join(".env"), b"SECRET=1").unwrap();
        std::fs::write(root.join("app.js"), b"console.log(1);").unwrap();
        let unicode_file = sub.join("héllo world.svg");
        std::fs::write(&unicode_file, b"<svg/>").unwrap();
        let root_canon = root.canonicalize().unwrap();
        let budget = AtomicUsize::new(0);

        let (mime, data) = resource(&root_canon, "app.js", &budget).unwrap();
        assert!(mime.contains("javascript") && mime.contains("charset=utf-8"));
        assert_eq!(data, b"console.log(1);");

        let (mime, data) = resource(&root_canon, "./app.js", &budget).unwrap();
        assert!(mime.contains("javascript"));
        assert_eq!(data, b"console.log(1);");

        let encoded = "%E7%B4%A0%E6%9D%90/h%C3%A9llo%20world.svg";
        let (mime, data) = resource(&root_canon, encoded, &budget).unwrap();
        assert_eq!(mime, "image/svg+xml; charset=utf-8");
        assert_eq!(data, b"<svg/>");

        for bad in [
            "",
            "../secret.txt",
            "%2e%2e/secret.txt",
            "..%2fsecret.txt",
            "a\\b",
            "a%5cb",
            "C:/Windows/win.ini",
            ".env",
            "sub/.git/config",
            "app.js%00.png",
        ] {
            assert!(resource(&root_canon, bad, &budget).is_none(), "expected block for {bad}");
        }

        // Session budget enforced
        let tight = AtomicUsize::new(MAX_SESSION_BYTES - 4);
        assert!(resource(&root_canon, "app.js", &tight).is_none());

        // Entry filename with literal %20 stays intact when read directly
        let pct_entry = root_canon.join("100%20scene.html");
        std::fs::write(&pct_entry, b"<h1>ok</h1>").unwrap();
        let (mime, data) = read_bounded(&pct_entry, &budget).unwrap();
        assert_eq!(mime, "text/html; charset=utf-8");
        assert_eq!(data, b"<h1>ok</h1>");

        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn temp_profile_cleans_up_on_drop() {
        let path = {
            let p = TempProfile::create().unwrap();
            let dir = p.0.clone();
            assert!(dir.is_dir());
            std::fs::write(dir.join("marker"), b"x").unwrap();
            dir
        };
        assert!(!path.exists());
    }
}
