use crate::{clip::*, wide};
use std::{
    ffi::OsString,
    os::windows::{ffi::OsStringExt, process::CommandExt},
    path::{Path, PathBuf},
    process::Command,
};
use windows_sys::Win32::{
    System::Threading::{BELOW_NORMAL_PRIORITY_CLASS, CREATE_NO_WINDOW},
    UI::Controls::Dialogs::*,
};

pub unsafe fn pick(seconds: u32) -> Option<PathBuf> {
    let mut buf = [0u16; 32768];
    let filter =
        wide("Animated images and video\0*.gif;*.mp4;*.m4v;*.mov;*.webm;*.mkv;*.avi;*.webp\0\0");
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
pub fn encode(root: &Path, src: &Path, rate: u32, seconds: u32, dest: &Path) -> io::Result<()> {
    if !src.is_file() {
        return Err(invalid());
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
            return Err(invalid());
        }
    }
    let f = Format::screen(rate);
    let Format {
        width,
        height,
        count,
        ..
    } = f;
    let vf=format!("fps={rate},scale={width}:{height}:force_original_aspect_ratio=increase:flags=lanczos:reset_sar=1,crop={width}:{height},setsar=1,untile=1x{count}");
    let file = File::create(dest)?;
    let mut child = Command::new(root.join("tools/ffmpeg.exe"))
        .creation_flags(CREATE_NO_WINDOW | BELOW_NORMAL_PRIORITY_CLASS)
        .args([
            "-nostdin",
            "-loglevel",
            "error",
            "-protocol_whitelist",
            "file",
            "-format_whitelist",
            "gif,mov,mp4,m4a,3gp,3g2,mj2,matroska,webm,avi,webp_pipe,webp,webp_anim",
            "-threads",
            "2",
            "-filter_threads",
            "1",
            "-t",
            &seconds.to_string(),
            "-i",
        ])
        .arg(src)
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
        .spawn()?;
    let result = pack(
        &mut BufReader::new(child.stdout.take().unwrap()),
        BufWriter::new(file),
        f,
    );
    let exit = child.wait()?;
    result?;
    if !exit.success() {
        return Err(invalid());
    }
    Clip::open(dest)?;
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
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
            (3440, 1440),
        ] {
            let f = Format::new(w, h, 24);
            assert_eq!((f.width, f.height), (w, h));
            assert!(w * h / f.count <= 400000);
            assert_eq!(h % (2 * f.count), 0);
        }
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
