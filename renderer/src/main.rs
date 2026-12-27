//! One-shot importer: render to stdout, never attached to the desktop.
mod web;
use glow::HasContext;
use std::{
    ffi::OsString,
    io::{ErrorKind, Write},
    path::{Path, PathBuf},
    ptr::{null, null_mut},
    time::Duration,
};
use windows_sys::Win32::{
    Foundation::HWND,
    Graphics::{Gdi::*, OpenGL::*},
    System::LibraryLoader::*,
    UI::WindowsAndMessaging::*,
};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

#[derive(Debug, PartialEq, Eq)]
struct Job {
    w: u32,
    h: u32,
    rate: u32,
    seconds: u32,
    fit: bool,
}

#[derive(Debug, PartialEq, Eq)]
enum Kind {
    Scene,
    Web,
}

struct HwndGuard(HWND);
impl Drop for HwndGuard {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                DestroyWindow(self.0);
            }
        }
    }
}

struct GlGuard {
    hwnd: HWND,
    dc: HDC,
    context: HGLRC,
}
impl Drop for GlGuard {
    fn drop(&mut self) {
        unsafe {
            if !self.context.is_null() {
                wglMakeCurrent(null_mut(), null_mut());
                wglDeleteContext(self.context);
            }
            if !self.dc.is_null() {
                ReleaseDC(self.hwnd, self.dc);
            }
        }
    }
}

fn main() {
    if let Err(e) = run() {
        eprintln!("{e}");
        std::process::exit(1);
    }
}

fn parse_job(args: &[OsString]) -> Result<(PathBuf, Kind, Job)> {
    if args.len() != 7 {
        return Err("Expected project, width, height, fps, seconds, fit".into());
    }
    let parse_u32 = |i: usize, label: &str| -> Result<u32> {
        let raw = args[i].to_string_lossy();
        raw.parse::<u32>()
            .map_err(|_| format!("Invalid {label}: {raw}").into())
    };
    let job = Job {
        w: parse_u32(2, "width")?,
        h: parse_u32(3, "height")?,
        rate: parse_u32(4, "fps")?,
        seconds: parse_u32(5, "seconds")?,
        fit: match args[6].to_string_lossy().as_ref() {
            "0" => false,
            "1" => true,
            other => return Err(format!("Invalid fit flag (expected 0 or 1): {other}").into()),
        },
    };
    if !(4..=3840).contains(&job.w)
        || !(4..=3840).contains(&job.h)
        || !(1..=30).contains(&job.rate)
        || !(1..=60).contains(&job.seconds)
    {
        return Err("Invalid capture size".into());
    }
    let path = Path::new(&args[1]).canonicalize()?;
    if !path.is_file() {
        return Err("Project entry must be a file".into());
    }
    let ext = path
        .extension()
        .unwrap_or_default()
        .to_string_lossy()
        .to_ascii_lowercase();
    let kind = match ext.as_str() {
        "html" | "htm" => Kind::Web,
        "pkg" | "json" => Kind::Scene,
        "" => return Err("Unsupported project file without extension".into()),
        other => return Err(format!("Unsupported project file extension: .{other}").into()),
    };
    Ok((path, kind, job))
}

fn format_scene_details(
    skipped: &[String],
    missing: &[apolline_scene::scene::Missing],
    has_assets: bool,
) -> String {
    let mut parts = Vec::new();
    if !missing.is_empty() {
        let list: Vec<String> = missing.iter().take(5).map(ToString::to_string).collect();
        let extra = missing.len().saturating_sub(list.len());
        let suffix = if extra > 0 {
            format!(" (+{extra} more)")
        } else {
            String::new()
        };
        parts.push(format!("unsupported features: {}{suffix}", list.join(", ")));
    }
    if !skipped.is_empty() {
        let list: Vec<&str> = skipped.iter().take(5).map(String::as_str).collect();
        let extra = skipped.len().saturating_sub(list.len());
        let suffix = if extra > 0 {
            format!(" (+{extra} more)")
        } else {
            String::new()
        };
        parts.push(format!("skipped layers: {}{suffix}", list.join("; ")));
    }
    if !has_assets {
        parts.push("Wallpaper Engine shared assets folder not found".to_owned());
    }
    parts.join(" | ")
}

fn check_gl_error(gl: &glow::Context, stage: &str) -> Result<()> {
    let err = unsafe { gl.get_error() };
    if err != glow::NO_ERROR {
        return Err(format!("OpenGL error during {stage}: 0x{err:04x}").into());
    }
    Ok(())
}

fn write_output(out: &mut impl Write, data: &[u8]) -> Result<()> {
    match out.write_all(data) {
        Ok(()) => Ok(()),
        Err(err) if err.kind() == ErrorKind::BrokenPipe => Err("Output pipe closed early".into()),
        Err(err) => Err(err.into()),
    }
}

fn run() -> Result<()> {
    let args: Vec<_> = std::env::args_os().collect();
    let (path, kind, job) = parse_job(&args)?;
    // Bound even a renderer stalled by a third-party asset or script.
    std::thread::spawn(|| {
        std::thread::sleep(Duration::from_secs(180));
        web::abort_active();
        eprintln!("Render timed out after 180s");
        std::process::exit(2);
    });
    unsafe {
        use windows_sys::Win32::UI::HiDpi::*;
        SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let hwnd = CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            windows_sys::core::w!("STATIC"),
            null(),
            WS_POPUP | WS_CLIPCHILDREN,
            -16000,
            -16000,
            job.w as _,
            job.h as _,
            null_mut(),
            null_mut(),
            GetModuleHandleW(null()),
            null(),
        );
        if hwnd.is_null() {
            return Err("No render surface".into());
        }
        let _hwnd_guard = HwndGuard(hwnd);
        match kind {
            Kind::Web => web::capture(hwnd, &path, &job),
            Kind::Scene => scene(hwnd, &path, &job),
        }
    }
}

unsafe fn scene(hwnd: HWND, path: &Path, j: &Job) -> Result<()> {
    let dc = GetDC(hwnd);
    if dc.is_null() {
        return Err("No device context for OpenGL surface".into());
    }
    let mut guard = GlGuard {
        hwnd,
        dc,
        context: null_mut(),
    };
    let pf = PIXELFORMATDESCRIPTOR {
        nSize: std::mem::size_of::<PIXELFORMATDESCRIPTOR>() as u16,
        nVersion: 1,
        dwFlags: PFD_DRAW_TO_WINDOW | PFD_SUPPORT_OPENGL | PFD_DOUBLEBUFFER,
        iPixelType: PFD_TYPE_RGBA,
        cColorBits: 32,
        cAlphaBits: 8,
        ..Default::default()
    };
    let index = ChoosePixelFormat(dc, &pf);
    if index == 0 || SetPixelFormat(dc, index, &pf) == 0 {
        return Err("No OpenGL pixel format".into());
    }
    let context = wglCreateContext(dc);
    if context.is_null() || wglMakeCurrent(dc, context) == 0 {
        if !context.is_null() {
            wglDeleteContext(context);
        }
        return Err("No OpenGL context".into());
    }
    guard.context = context;
    let dll = GetModuleHandleW(windows_sys::core::w!("opengl32.dll"));
    let gl = glow::Context::from_loader_function_cstr(|name| {
        let p = name.as_ptr().cast();
        wglGetProcAddress(p)
            .or_else(|| GetProcAddress(dll, p))
            .map_or(null(), |f| f as *const _)
    });
    let gl_version = gl.version();
    let gl_info = format!(
        "OpenGL {}.{} ({})",
        gl_version.major,
        gl_version.minor,
        gl.get_parameter_string(glow::RENDERER)
    );
    if gl_version.major < 3 {
        return Err(format!("Unsupported OpenGL context (need 3.3+): {gl_info}").into());
    }
    let assets = std::env::var_os("ProgramFiles(x86)")
        .map(PathBuf::from)
        .map(|p| p.join("Steam/steamapps/common/wallpaper_engine/assets"))
        .filter(|p| p.is_dir());
    let has_assets = assets.is_some();
    let project = apolline_scene::Project::open_entry(path, assets.as_deref())?;
    let scene = project.scene()?;
    if !scene.size.0.is_finite()
        || !scene.size.1.is_finite()
        || scene.size.0 <= 0.0
        || scene.size.1 <= 0.0
    {
        return Err(format!("Invalid scene size: {:?}", scene.size).into());
    }
    let missing = scene.missing();
    let (layers, skipped) = project.layers(&scene);
    if layers.is_empty() {
        let detail = format_scene_details(&skipped, &missing, has_assets);
        if detail.is_empty() {
            return Err("No supported scene layers".into());
        }
        return Err(format!("No supported scene layers ({detail})").into());
    }
    if !skipped.is_empty() || !missing.is_empty() {
        let detail = format_scene_details(&skipped, &missing, has_assets);
        eprintln!(
            "Rendering {} supported layers; {} omitted layers and {} unsupported features ({detail})",
            layers.len(),
            skipped.len(),
            missing.len()
        );
    }
    while gl.get_error() != glow::NO_ERROR {}
    let mut renderer = apolline_scene::Renderer::new(&gl, &scene, &layers)
        .map_err(|e| format!("Scene renderer init failed [{gl_info}]: {e}"))?;
    drop(layers);
    if let Some(stage) = project.stage(&scene)? {
        renderer.script(stage);
    }
    let (w, h) = (j.w as i32, j.h as i32);
    let fb = gl.create_framebuffer()?;
    let rb = gl.create_renderbuffer()?;
    let render_res = (|| -> Result<()> {
        gl.bind_renderbuffer(glow::RENDERBUFFER, Some(rb));
        gl.renderbuffer_storage(glow::RENDERBUFFER, glow::RGBA8, w, h);
        gl.bind_framebuffer(glow::FRAMEBUFFER, Some(fb));
        gl.framebuffer_renderbuffer(
            glow::FRAMEBUFFER,
            glow::COLOR_ATTACHMENT0,
            glow::RENDERBUFFER,
            Some(rb),
        );
        if gl.check_framebuffer_status(glow::FRAMEBUFFER) != glow::FRAMEBUFFER_COMPLETE {
            return Err(format!("Incomplete scene surface [{gl_info}]").into());
        }
        gl.pixel_store_i32(glow::PACK_ALIGNMENT, 1);
        check_gl_error(&gl, "framebuffer setup")?;
        let mut pixels = vec![0u8; (j.w as usize) * (j.h as usize) * 4];
        let mut out = std::io::stdout().lock();
        let total = j.rate * j.seconds;
        let dt = 1. / j.rate as f32;
        use apolline_scene::render::Fit;
        let fit = if j.fit { Fit::Contain } else { Fit::Cover };
        let mut any_visible_rgb = false;
        for i in 0..total {
            let t = i as f32 * dt;
            renderer.animate(&gl, t, dt);
            renderer.draw_timed(&gl, (j.w, j.h), fit, t, dt);
            gl.read_pixels(
                0,
                0,
                w,
                h,
                glow::RGBA,
                glow::UNSIGNED_BYTE,
                glow::PixelPackData::Slice(Some(&mut pixels)),
            );
            if i == 0 || i + 1 == total {
                check_gl_error(&gl, if i == 0 { "first frame" } else { "final frame" })?;
            }
            if !any_visible_rgb && pixels.chunks_exact(4).any(|px| px[0] | px[1] | px[2] != 0) {
                any_visible_rgb = true;
            }
            write_output(&mut out, &pixels)?;
        }
        out.flush()?;
        if !any_visible_rgb && (!skipped.is_empty() || !missing.is_empty()) {
            eprintln!("Warning: rendered scene output is completely black and some layers/features were omitted");
        }
        Ok(())
    })();
    renderer.delete(&gl);
    gl.delete_renderbuffer(rb);
    gl.delete_framebuffer(fb);
    render_res
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(items: &[&str]) -> Vec<OsString> {
        items.iter().map(OsString::from).collect()
    }

    #[test]
    fn apolline_scene_util_layers_and_video_texture_fixes() {
        // 1. Video texture (flags & 0x20) returns a clear MP4 diagnostic instead of truncated mipmap
        let mut tex = Vec::new();
        tex.extend_from_slice(b"TEXV0005\0TEXI0001\0");
        tex.extend_from_slice(&0i32.to_le_bytes());
        tex.extend_from_slice(&0x22u32.to_le_bytes());
        tex.extend_from_slice(&[0u8; 32]);
        let err = apolline_scene::tex::Texture::parse(&tex).err().expect("video tex should error");
        assert!(err.to_string().contains("video textures (MP4)"), "unexpected err: {err}");

        // 2. Built-in solidlayer/projectlayer fallbacks resolve without Wallpaper Engine shared assets
        let dir = std::env::temp_dir().join(format!("luma-util-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("project.json"), r#"{"type":"scene","file":"scene.json"}"#).unwrap();
        std::fs::write(
            dir.join("scene.json"),
            r#"{"general":{"orthogonalprojection":{"width":1920,"height":1080}},"objects":[{"id":1,"name":"bg","image":"models/util/solidlayer.json","size":"1920 1080","origin":"960 540 0","color":"0.1 0.2 0.3"},{"id":2,"name":"comp","image":"models/util/projectlayer.json","size":"1920 1080","origin":"960 540 0"}]}"#,
        ).unwrap();
        let project = apolline_scene::project::Project::open(&dir, None).unwrap();
        let scene = project.scene().unwrap();
        let (layers, skipped) = project.layers(&scene);
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(layers.len(), 2, "both solidlayer and projectlayer should resolve; skipped: {skipped:?}");
        assert!(skipped.is_empty(), "unexpected skipped layers: {skipped:?}");
    }

    #[test]
    fn parse_job_validates_bounds_and_fit() {
        let dir = std::env::temp_dir().join(format!("luma-main-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let pkg = dir.join("scene.pkg");
        let html = dir.join("index.html");
        let mp4 = dir.join("clip.mp4");
        std::fs::write(&pkg, b"").unwrap();
        std::fs::write(&html, b"").unwrap();
        std::fs::write(&mp4, b"").unwrap();

        let (_, kind, job) = parse_job(&args(&[
            "LumaRender",
            pkg.to_str().unwrap(),
            "1080",
            "1920",
            "15",
            "4",
            "1",
        ]))
        .unwrap();
        assert_eq!(kind, Kind::Scene);
        assert_eq!(
            job,
            Job {
                w: 1080,
                h: 1920,
                rate: 15,
                seconds: 4,
                fit: true,
            }
        );

        let (_, kind, job) = parse_job(&args(&[
            "LumaRender",
            html.to_str().unwrap(),
            "3440",
            "1440",
            "10",
            "2",
            "0",
        ]))
        .unwrap();
        assert_eq!(kind, Kind::Web);
        assert!(!job.fit);

        assert!(parse_job(&args(&["LumaRender", pkg.to_str().unwrap()])).is_err());
        assert!(parse_job(&args(&["LumaRender", pkg.to_str().unwrap(), "3", "100", "2", "1", "0"])).is_err());
        assert!(parse_job(&args(&["LumaRender", pkg.to_str().unwrap(), "100", "3841", "2", "1", "0"])).is_err());
        assert!(parse_job(&args(&["LumaRender", pkg.to_str().unwrap(), "100", "100", "31", "1", "0"])).is_err());
        assert!(parse_job(&args(&["LumaRender", pkg.to_str().unwrap(), "100", "100", "2", "61", "0"])).is_err());
        assert!(parse_job(&args(&["LumaRender", pkg.to_str().unwrap(), "100", "100", "2", "1", "2"])).is_err());
        assert!(parse_job(&args(&["LumaRender", pkg.to_str().unwrap(), "100", "100", "2", "1", "yes"])).is_err());
        assert!(parse_job(&args(&["LumaRender", mp4.to_str().unwrap(), "100", "100", "2", "1", "0"])).is_err());
        assert!(parse_job(&args(&["LumaRender", dir.to_str().unwrap(), "100", "100", "2", "1", "0"])).is_err());
        assert!(parse_job(&args(&[
            "LumaRender",
            dir.join("missing.html").to_str().unwrap(),
            "100",
            "100",
            "2",
            "1",
            "0",
        ]))
        .is_err());

        let _ = std::fs::remove_dir_all(&dir);
    }
}
