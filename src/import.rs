use crate::{clip::*, wide};
use std::{
    ffi::OsString,
    os::windows::{ffi::OsStringExt, io::AsRawHandle, process::CommandExt},
    path::{Path, PathBuf},
    process::{Child, ChildStderr, Command},
};
use windows_sys::Win32::{
    Foundation::{CloseHandle, HANDLE},
    System::{
        JobObjects::{
            AssignProcessToJobObject, CreateJobObjectW, JobObjectExtendedLimitInformation,
            SetInformationJobObject, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
            JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
        },
        Threading::{BELOW_NORMAL_PRIORITY_CLASS, CREATE_NO_WINDOW},
    },
    UI::Controls::Dialogs::*,
};

struct Job(HANDLE);
impl Job {
    fn new() -> Option<Self> {
        unsafe {
            let h = CreateJobObjectW(std::ptr::null(), std::ptr::null());
            if h.is_null() {
                return None;
            }
            let mut info = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
            info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            if SetInformationJobObject(
                h,
                JobObjectExtendedLimitInformation,
                (&info as *const JOBOBJECT_EXTENDED_LIMIT_INFORMATION).cast(),
                std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            ) == 0
            {
                CloseHandle(h);
                return None;
            }
            Some(Self(h))
        }
    }
    fn assign(&self, child: &Child) {
        unsafe {
            let _ = AssignProcessToJobObject(self.0, child.as_raw_handle() as HANDLE);
        }
    }
}
impl Drop for Job {
    fn drop(&mut self) {
        unsafe {
            CloseHandle(self.0);
        }
    }
}

struct ChildGuard(Option<Child>);
impl ChildGuard {
    fn new(child: Child, job: Option<&Job>) -> Self {
        if let Some(j) = job {
            j.assign(&child);
        }
        Self(Some(child))
    }
    fn kill(&mut self) {
        if let Some(c) = self.0.as_mut() {
            let _ = c.kill();
        }
    }
    fn wait(mut self) -> io::Result<std::process::ExitStatus> {
        self.0.take().unwrap().wait()
    }
}
impl Drop for ChildGuard {
    fn drop(&mut self) {
        if let Some(mut c) = self.0.take() {
            let _ = c.kill();
            let _ = c.wait();
        }
    }
}

fn drain_stderr(stderr: Option<ChildStderr>) -> Option<std::thread::JoinHandle<String>> {
    let mut pipe = stderr?;
    Some(std::thread::spawn(move || {
        let mut kept = Vec::new();
        let mut chunk = [0u8; 512];
        while let Ok(n) = pipe.read(&mut chunk) {
            if n == 0 {
                break;
            }
            let room = 2048usize.saturating_sub(kept.len());
            if room > 0 {
                kept.extend_from_slice(&chunk[..n.min(room)]);
            }
        }
        String::from_utf8_lossy(&kept).trim().to_string()
    }))
}
fn join_stderr(handle: Option<std::thread::JoinHandle<String>>) -> String {
    handle
        .and_then(|h| h.join().ok())
        .unwrap_or_default()
}
pub fn sanitize_error(raw: &str, max_chars: usize) -> String {
    let lines: Vec<String> = raw
        .lines()
        .map(|line| {
            line.chars()
                .map(|c| if c.is_control() { ' ' } else { c })
                .collect::<String>()
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ")
        })
        .filter(|s| !s.is_empty())
        .collect();
    // If LumaRender emitted a "Rendering N supported layers..." info line before a fatal error,
    // surface the fatal error first so truncation never hides the real cause.
    let has_fatal = lines.iter().any(|l| !l.starts_with("Rendering "));
    let ordered = lines
        .iter()
        .filter(|l| !has_fatal || !l.starts_with("Rendering "));
    let mut out = String::new();
    for trimmed in ordered {
        if !out.is_empty() {
            out.push_str(" — ");
        }
        out.push_str(trimmed);
        if out.chars().count() >= max_chars {
            break;
        }
    }
    if out.chars().count() > max_chars {
        let keep = max_chars.saturating_sub(1);
        let mut truncated: String = out.chars().take(keep).collect();
        while truncated.ends_with(' ') || truncated.ends_with('—') {
            truncated.pop();
        }
        truncated.push('…');
        truncated
    } else {
        out
    }
}

fn detail_error(base: &str, detail: &str) -> io::Error {
    let clean = sanitize_error(detail, 320);
    if clean.is_empty() {
        io::Error::new(io::ErrorKind::InvalidData, base)
    } else {
        io::Error::new(io::ErrorKind::InvalidData, format!("{base}: {clean}"))
    }
}

pub unsafe fn pick(seconds: u32) -> Option<PathBuf> {
    let mut buf = [0u16; 32768];
    let filter =
        wide("Images and video\0*.gif;*.mp4;*.m4v;*.mov;*.webm;*.mkv;*.avi;*.webp;*.png;*.jpg;*.jpeg;*.bmp;*.wmv;*.flv;*.ts;*.m2ts;*.mpg;*.mpeg;*.ogv\0\0");
    let title = wide(&format!(
        "Luma  /  Choose a loop  (first {seconds} seconds)"
    ));
    let mut dialog = OPENFILENAMEW {
        lStructSize: std::mem::size_of::<OPENFILENAMEW>() as u32,
        lpstrFile: buf.as_mut_ptr(),
        nMaxFile: buf.len() as u32,
        lpstrFilter: filter.as_ptr(),
        lpstrTitle: title.as_ptr(),
        Flags: OFN_NOCHANGEDIR | OFN_EXPLORER | OFN_PATHMUSTEXIST | OFN_FILEMUSTEXIST,
        ..Default::default()
    };
    if GetOpenFileNameW(&mut dialog) == 0 {
        return None;
    }
    let len = buf.iter().position(|&c| c == 0)?;
    Some(OsString::from_wide(&buf[..len]).into())
}

use std::{
    fs::File,
    io::{self, BufRead, BufReader, BufWriter, Read, Write},
    process::Stdio,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{GetSystemMetrics, SM_CXSCREEN, SM_CYSCREEN};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Format {
    pub width: usize,
    pub height: usize,
    pub count: usize,
    pub fps: u32,
}
impl Format {
    pub fn new(w: usize, h: usize, fps: u32) -> Self {
        let (w, h) = (w.max(4), h.max(2));
        let scale = if fps == 15 { 0.5_f64 } else { 1.0_f64 }
            .min(3840. / w as f64)
            .min(3840. / h as f64);
        let width = ((w as f64 * scale) as usize / 4 * 4).max(4);
        let mut height = ((h as f64 * scale) as usize / 2 * 2).max(2);
        loop {
            if let Some(count) = (1..=64).find(|c| {
                height.is_multiple_of(2 * c) && height / c <= 512 && width * (height / c) <= 400000
            }) {
                return Self {
                    width,
                    height,
                    count,
                    fps,
                };
            }
            height -= 2;
        }
    }
    pub fn screen(fps: u32) -> Self {
        unsafe {
            Self::new(
                GetSystemMetrics(SM_CXSCREEN) as usize,
                GetSystemMetrics(SM_CYSCREEN) as usize,
                fps,
            )
        }
    }
}
// Parse only the local encoder's metadata-free baseline MJPEG output.
fn band(input: &mut impl BufRead, out: &mut Vec<u8>) -> io::Result<bool> {
    let start = out.len();
    out.extend([0; 4]);
    loop {
        let used = out.len() - start - 4;
        let n = input
            .by_ref()
            .take((LIMIT - used) as u64)
            .read_until(0xd9, out)?;
        if n == 0 {
            return if used == 0 { Ok(false) } else { Err(invalid()) };
        }
        if out.ends_with(&[255, 217]) {
            if !out[start + 4..].starts_with(&[255, 216]) {
                return Err(invalid());
            }
            out[start..start + 4].copy_from_slice(&((used + n) as u32).to_le_bytes());
            return Ok(true);
        }
    }
}
const FORMATS:&str="gif,mov,mp4,m4a,3gp,3g2,mj2,matroska,webm,avi,webp_pipe,webp,webp_anim,png_pipe,jpeg_pipe,bmp_pipe,asf,flv,mpeg,mpegts,ogg";
const CACHE_LIMIT: u64 = 256 * 1024 * 1024;
fn reserve(total: u64, size: u64) -> io::Result<u64> {
    total
        .checked_add(size)
        .filter(|n| *n <= CACHE_LIMIT)
        .ok_or_else(|| io::Error::from(io::ErrorKind::FileTooLarge))
}
fn pack(input: &mut impl BufRead, mut output: impl Write, f: Format) -> io::Result<()> {
    let mut total = START;
    output.write_all(MAGIC)?;
    for n in [f.width, f.height / f.count, f.count, f.fps as usize] {
        output.write_all(&(n as u32).to_le_bytes())?;
    }
    let mut last = Vec::new();
    let mut frame = Vec::new();
    let mut duration = 0u32;
    loop {
        frame.clear();
        let done = !band(input, &mut frame)?;
        if !done {
            for _ in 1..f.count {
                if !band(input, &mut frame)? {
                    return Err(invalid());
                }
            }
            if frame == last && duration < 1800 {
                duration += 1;
                continue;
            }
        }
        if duration > 0 {
            total = reserve(total, 8 + last.len() as u64)?;
            output.write_all(&(last.len() as u32).to_le_bytes())?;
            output.write_all(&duration.to_le_bytes())?;
            output.write_all(&last)?;
        }
        if done {
            if duration == 0 {
                return Err(invalid());
            }
            return output.flush();
        }
        std::mem::swap(&mut frame, &mut last);
        duration = 1;
    }
}
pub fn encode(
    root: &Path,
    src: &Path,
    rate: u32,
    seconds: u32,
    dest: &Path,
    fit: bool,
) -> io::Result<()> {
    if !src.is_file() {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            "Source file not found or is not a regular file",
        ));
    }
    let tools = root.join("tools");
    if !tools.join("ffmpeg.exe").is_file() {
        std::fs::create_dir_all(&tools)?;
        let ps = PathBuf::from(std::env::var_os("SystemRoot").ok_or_else(invalid)?)
            .join(r"System32\WindowsPowerShell\v1.0\powershell.exe");
        let status = Command::new(ps)
            .args([
                "-NoProfile",
                "-NonInteractive",
                "-Command",
                include_str!("../tools/fetch-ffmpeg.ps1").trim_start_matches('\u{feff}'),
            ])
            .env("LUMA_TOOLS", &tools)
            .creation_flags(CREATE_NO_WINDOW | BELOW_NORMAL_PRIORITY_CLASS)
            .status()?;
        if !status.success() || !tools.join("ffmpeg.exe").is_file() {
            return Err(io::Error::new(
                io::ErrorKind::NotFound,
                "Could not download tools\\ffmpeg.exe",
            ));
        }
    }
    let f = Format::screen(rate);
    let Format {
        width,
        height,
        count,
        ..
    } = f;
    let ext = src
        .extension()
        .unwrap_or_default()
        .to_string_lossy()
        .to_ascii_lowercase();
    let web = matches!(ext.as_str(), "htm" | "html");
    let scene = matches!(ext.as_str(), "pkg" | "json");
    if (web || scene) && !tools.join("LumaRender.exe").is_file() {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            "Missing tools\\LumaRender.exe",
        ));
    }
    let audio = dest.parent().unwrap_or(root).join("pending.wav");
    if audio.exists() {
        std::fs::remove_file(&audio)?;
    }
    let layout = if fit {
        format!("scale={width}:{height}:force_original_aspect_ratio=decrease:force_divisible_by=2:flags=lanczos:reset_sar=1,pad={width}:{height}:(ow-iw)/2:(oh-ih)/2:black")
    } else {
        format!("scale={width}:{height}:force_original_aspect_ratio=increase:force_divisible_by=2:flags=lanczos:reset_sar=1,crop={width}:{height}")
    };
    let flip = if scene { "vflip," } else { "" };
    let vf = format!("{flip}fps={rate},{layout},setsar=1,untile=1x{count}");
    let file = File::create(dest)?;
    let job = Job::new();
    let mut ffmpeg = Command::new(tools.join("ffmpeg.exe"));
    ffmpeg
        .creation_flags(CREATE_NO_WINDOW | BELOW_NORMAL_PRIORITY_CLASS)
        .args([
            "-nostdin",
            "-loglevel",
            "error",
            "-threads",
            "2",
            "-filter_threads",
            "1",
        ]);
    let mut renderer = None;
    let mut renderer_stderr = None;
    if web || scene {
        let mut child = Command::new(tools.join("LumaRender.exe"))
            .creation_flags(CREATE_NO_WINDOW | BELOW_NORMAL_PRIORITY_CLASS)
            .arg(src)
            .args([
                width.to_string(),
                height.to_string(),
                rate.to_string(),
                seconds.to_string(),
                (fit as u8).to_string(),
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()?;
        let helper_out = child.stdout.take().ok_or_else(invalid)?;
        renderer_stderr = drain_stderr(child.stderr.take());
        renderer = Some(ChildGuard::new(child, job.as_ref()));
        if scene {
            ffmpeg.args([
                "-f",
                "rawvideo",
                "-pixel_format",
                "rgba",
                "-video_size",
                &format!("{width}x{height}"),
            ]);
        } else {
            ffmpeg.args(["-f", "mjpeg"]);
        }
        ffmpeg
            .args(["-framerate", &rate.to_string(), "-i", "pipe:0"])
            .stdin(helper_out);
    } else {
        ffmpeg
            .stdin(Stdio::null())
            .args([
                "-protocol_whitelist",
                "file",
                "-format_whitelist",
                FORMATS,
                "-t",
                &seconds.to_string(),
                "-i",
            ])
            .arg(src);
    }
    let mut child = ffmpeg
        .args([
            "-map",
            "0:v:0",
            "-an",
            "-sn",
            "-dn",
            "-vf",
            &vf,
            "-fps_mode",
            "passthrough",
            "-threads",
            "2",
            "-pix_fmt",
            "yuvj420p",
            "-q:v",
            "2",
            "-f",
            "mjpeg",
            "pipe:1",
        ])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    drop(ffmpeg);
    let ffmpeg_out = child.stdout.take().ok_or_else(invalid)?;
    let ffmpeg_stderr = drain_stderr(child.stderr.take());
    let mut child = ChildGuard::new(child, job.as_ref());
    let result = {
        let mut reader = BufReader::new(ffmpeg_out);
        pack(&mut reader, BufWriter::new(file), f)
    };
    if result.is_err() {
        child.kill();
    }
    let exit = child.wait()?;
    let ff_msg = join_stderr(ffmpeg_stderr);
    let mut helper_status = None;
    if let Some(mut helper) = renderer {
        if result.is_err() || !exit.success() {
            helper.kill();
        }
        helper_status = Some(helper.wait()?);
    }
    let r_msg = join_stderr(renderer_stderr);
    if let Err(e) = &result {
        if e.kind() == io::ErrorKind::FileTooLarge {
            return Err(io::Error::from(io::ErrorKind::FileTooLarge));
        }
    }
    if let Some(status) = helper_status {
        if !status.success() {
            let detail = if !r_msg.is_empty() { &r_msg } else { &ff_msg };
            return Err(detail_error("Renderer failed", detail));
        }
    }
    if !exit.success() {
        let detail = if !ff_msg.is_empty() { &ff_msg } else { &r_msg };
        return Err(detail_error("Encoder failed", detail));
    }
    if let Err(e) = result {
        let detail = if !r_msg.is_empty() { &r_msg } else { &ff_msg };
        if !detail.is_empty() {
            return Err(detail_error("Import failed", detail));
        }
        return Err(e);
    }
    Clip::open(dest)?;
    if !web
        && !scene
        && !matches!(
            ext.as_str(),
            "gif" | "png" | "jpg" | "jpeg" | "bmp" | "webp"
        )
    {
        // Decode only the selected interval. Audio is streamed by WinMM only on request.
        let ok = Command::new(tools.join("ffmpeg.exe"))
            .creation_flags(CREATE_NO_WINDOW | BELOW_NORMAL_PRIORITY_CLASS)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .args([
                "-nostdin",
                "-y",
                "-loglevel",
                "quiet",
                "-protocol_whitelist",
                "file",
                "-format_whitelist",
                FORMATS,
                "-i",
            ])
            .arg(src)
            .args([
                "-map",
                "0:a:0",
                "-vn",
                "-sn",
                "-dn",
                "-t",
                &seconds.to_string(),
                "-ac",
                "2",
                "-ar",
                "44100",
                "-c:a",
                "pcm_s16le",
                "-f",
                "wav",
            ])
            .arg(&audio)
            .spawn()
            .and_then(|c| ChildGuard::new(c, job.as_ref()).wait())
            .is_ok_and(|s| s.success());
        // Allow up to 1 s slack for container/codec packet flushing past -t.
        if !ok
            || !audio
                .metadata()
                .is_ok_and(|m| m.len() > 80 && m.len() <= (seconds as u64 + 1) * 176400)
        {
            let _ = std::fs::remove_file(&audio);
        }
    }
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn error_sanitization_and_truncation() {
        let cleaned = sanitize_error("  line one\r\n\x07\nline   two  ", 100);
        assert_eq!(cleaned, "line one — line two");
        let short = sanitize_error("abcdefghijklmnopqrstuvwxyz", 10);
        assert_eq!(short.chars().count(), 10);
        assert!(short.ends_with('…'));
        let err = detail_error("Renderer failed", "  missing shader\ncommon.h  ");
        assert_eq!(err.to_string(), "Renderer failed: missing shader — common.h");
        let fatal = sanitize_error("Rendering 198 supported layers; lots of info...\nScene renderer init failed: GPU budget exceeded", 120);
        assert!(fatal.starts_with("Scene renderer init failed"));
    }
    #[test]
    fn cache_cap() {
        assert!(reserve(CACHE_LIMIT - 8, 8).is_ok());
        assert!(reserve(CACHE_LIMIT, 1).is_err());
    }
    #[test]
    fn screens() {
        for (w, h) in [
            (1920, 1080),
            (1920, 1200),
            (2560, 1440),
            (3840, 2160),
            (1080, 1920),
            (2560, 3200),
            (3440, 1440),
            (1280, 1024),
        ] {
            let f = Format::new(w, h, 24);
            assert_eq!((f.width, f.height), (w, h));
            assert!(w * h / f.count <= 400000);
            assert_eq!(h % (2 * f.count), 0);
        }
        let laptop = Format::new(1366, 768, 24);
        assert_eq!((laptop.width, laptop.height), (1364, 768));
        assert!(laptop.width * laptop.height / laptop.count <= 400000);
        assert_eq!(laptop.height % (2 * laptop.count), 0);
        let zero = Format::new(0, 0, 24);
        assert_eq!((zero.width, zero.height, zero.count), (4, 2, 1));
    }
    #[test]
    fn eco() {
        let f = Format::new(1920, 1200, 15);
        assert_eq!((f.width, f.height), (960, 600));
    }
    #[test]
    fn duplicates() {
        let mut bytes = vec![];
        let f = Format::new(320, 180, 24);
        pack(
            &mut &[255, 216, 255, 217, 255, 216, 255, 217][..],
            &mut bytes,
            f,
        )
        .unwrap();
        assert_eq!(bytes.len(), 40);
        assert_eq!(bytes[28], 2);
    }
    #[test]
    fn reject_partial() {
        assert!(pack(
            &mut &[255, 216, 255, 217][..],
            vec![],
            Format::new(1920, 1080, 24)
        )
        .is_err());
    }
    #[test]
    fn reject_oversized() {
        assert!(band(&mut &vec![1; LIMIT + 1][..], &mut vec![]).is_err());
    }
}
