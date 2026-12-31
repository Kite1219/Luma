use super::*;
use std::os::windows::ffi::OsStrExt;
use std::path::Path;

#[link(name = "winmm")]
unsafe extern "system" {
    fn mciSendStringW(command: *const u16, result: *mut u16, size: u32, hwnd: HWND) -> u32;
}
#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetShortPathNameW(long: *const u16, short: *mut u16, size: u32) -> u32;
}
fn send_wide(command: &[u16], out: Option<&mut [u16]>) -> bool {
    let (ptr, len) = match out {
        Some(buf) => (buf.as_mut_ptr(), buf.len() as u32),
        None => (null_mut(), 0),
    };
    unsafe { mciSendStringW(command.as_ptr(), ptr, len, null_mut()) == 0 }
}
fn send(command: &str) -> bool {
    send_wide(&wide(command), None)
}
fn strip_verbatim(units: &[u16]) -> Vec<u16> {
    const PREFIX: &[u16] = &[b'\\' as u16, b'\\' as u16, b'?' as u16, b'\\' as u16];
    const UNC: &[u16] = &[b'U' as u16, b'N' as u16, b'C' as u16, b'\\' as u16];
    if units.starts_with(PREFIX) {
        let rest = &units[PREFIX.len()..];
        if rest.len() >= 4
            && rest[..4]
                .iter()
                .zip(UNC)
                .all(|(&a, &b)| u8::try_from(a).is_ok_and(|x| x.eq_ignore_ascii_case(&(b as u8))))
        {
            let mut unc = vec![b'\\' as u16, b'\\' as u16];
            unc.extend_from_slice(&rest[4..]);
            return unc;
        }
        if rest.len() >= 2 && rest[1] == b':' as u16 {
            return rest.to_vec();
        }
    }
    units.to_vec()
}
fn short_path_if_long(units: Vec<u16>) -> Vec<u16> {
    if units.len() < 248 {
        return units;
    }
    let mut nul = units.clone();
    nul.push(0);
    let needed = unsafe { GetShortPathNameW(nul.as_ptr(), null_mut(), 0) };
    if needed == 0 || needed > 4096 {
        return units;
    }
    let mut buf = vec![0u16; needed as usize];
    let written = unsafe { GetShortPathNameW(nul.as_ptr(), buf.as_mut_ptr(), needed) };
    if written > 0 && written < needed {
        buf.truncate(written as usize);
        buf
    } else {
        units
    }
}
fn build_open_command(path: &Path) -> Option<Vec<u16>> {
    let raw: Vec<u16> = path.as_os_str().encode_wide().collect();
    if raw.is_empty() {
        return None;
    }
    let units = strip_verbatim(&short_path_if_long(raw));
    if units.is_empty()
        || units
            .iter()
            .any(|&u| u == 0 || u == b'"' as u16 || u == b'\r' as u16 || u == b'\n' as u16)
    {
        return None;
    }
    let mut cmd: Vec<u16> = "open \"".encode_utf16().collect();
    cmd.extend_from_slice(&units);
    cmd.extend("\" type waveaudio alias lumatrack\0".encode_utf16());
    Some(cmd)
}
fn query_ms(command: &str) -> Option<u64> {
    let mut buf = [0u16; 64];
    if !send_wide(&wide(command), Some(&mut buf)) {
        return None;
    }
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16(&buf[..end]).ok()?.trim().parse().ok()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Track {
    Missing,
    Silent,
    Available,
}

// Luma imports signed 16-bit PCM. Ignore metadata, including FFmpeg's LIST chunk.
fn has_signal(mut f: fs::File) -> std::io::Result<bool> {
    use std::io::{Read, Seek, SeekFrom};
    let mut header = [0; 12];
    f.read_exact(&mut header)?;
    if &header[..4] != b"RIFF" || &header[8..] != b"WAVE" {
        return Ok(true);
    }
    loop {
        let mut chunk = [0; 8];
        f.read_exact(&mut chunk)?;
        let len = u32::from_le_bytes(chunk[4..].try_into().unwrap()) as usize;
        if &chunk[..4] != b"data" {
            f.seek(SeekFrom::Current((len + len % 2) as i64))?;
            continue;
        }
        let mut left = len;
        let mut buf = [0; 8192];
        while left > 0 {
            let n = left.min(buf.len());
            f.read_exact(&mut buf[..n])?;
            if buf[..n].iter().any(|&v| v != 0) {
                return Ok(true);
            }
            left -= n;
        }
        return Ok(false);
    }
}
pub fn track(root: &Path, custom: bool) -> Track {
    if !custom {
        return Track::Missing;
    }
    match fs::File::open(root.join("Mine.wav")).and_then(has_signal) {
        Ok(true) => Track::Available,
        Ok(false) => Track::Silent,
        Err(_) => Track::Missing,
    }
}

#[derive(Default)]
pub struct Audio {
    pub enabled: bool,
    playing: bool,
    length_ms: Option<u64>,
}
impl Audio {
    pub fn stop(&mut self) {
        if self.playing {
            send("close lumatrack");
            self.playing = false;
            self.length_ms = None;
        }
    }
    pub fn sync(&mut self, root: &Path, active: bool, clip: &Clip, restart: bool) {
        if !self.enabled || !active {
            self.stop();
            return;
        }
        if self.playing && !restart {
            return;
        }
        if !self.playing {
            let path = root.join("Mine.wav");
            let Some(cmd) = path.is_file().then(|| build_open_command(&path)).flatten() else {
                self.enabled = false;
                return;
            };
            let opened = send_wide(&cmd, None) || {
                send("close lumatrack");
                send_wide(&cmd, None)
            };
            if !opened {
                self.enabled = false;
                return;
            }
            self.playing = true;
            if !send("set lumatrack time format milliseconds") {
                self.stop();
                self.enabled = false;
                return;
            }
            self.length_ms = query_ms("status lumatrack length");
        }
        let mut pos = clip.tick as u64 * 1000 / clip.fps as u64;
        if let Some(len) = self.length_ms {
            if len == 0 {
                self.stop();
                self.enabled = false;
                return;
            }
            if pos >= len {
                if restart {
                    pos = 0;
                } else {
                    // Track is shorter than the current clip position; wait until the loop wraps.
                    return;
                }
            }
        }
        if !send(&format!("play lumatrack from {pos}")) {
            self.stop();
            self.enabled = false;
        }
    }
}
impl Drop for Audio {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct TempDir(PathBuf);
    impl TempDir {
        fn new(name: &str) -> Self {
            let p = std::env::temp_dir().join(format!(
                "luma-{name}-{}-{}",
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap()
                    .as_nanos()
            ));
            fs::create_dir_all(&p).unwrap();
            Self(p)
        }
    }
    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn write_wav(path: &Path, ms: u32) {
        let rate = 8000u32;
        let samples = rate * ms / 1000;
        let data_len = samples * 2;
        let mut wave = b"RIFF".to_vec();
        wave.extend_from_slice(&(36 + data_len).to_le_bytes());
        wave.extend_from_slice(b"WAVEfmt ");
        wave.extend_from_slice(&16u32.to_le_bytes());
        for v in [1u16, 1, rate as u16, 0, (rate * 2) as u16, 0, 2, 16] {
            wave.extend_from_slice(&v.to_le_bytes());
        }
        wave.extend_from_slice(b"data");
        wave.extend_from_slice(&data_len.to_le_bytes());
        wave.resize(44 + data_len as usize, 0);
        fs::write(path, wave).unwrap();
    }

    #[test]
    fn audio_starts_muted_and_releases_on_pause() {
        let root = TempDir::new("audio");
        let path = root.0.join("Mine.wav");
        assert_eq!(track(&root.0, true), Track::Missing);
        write_wav(&path, 1000);
        assert_eq!(track(&root.0, true), Track::Silent);
        let mut data = fs::read(&path).unwrap();
        for v in data[44..].iter_mut().step_by(4) {
            *v = 1;
        }
        fs::write(&path, data).unwrap();
        assert_eq!(track(&root.0, true), Track::Available);
        assert_eq!(track(&root.0, false), Track::Missing);
        let clip = Clip::open(Path::new("Moonrise.luma")).unwrap();
        let mut audio = Audio::default();
        audio.sync(&root.0, true, &clip, false);
        assert!(!audio.playing);
        audio.enabled = true;
        audio.sync(&root.0, true, &clip, false);
        assert!(audio.playing);
        assert_eq!(audio.length_ms, Some(1000));
        std::thread::sleep(std::time::Duration::from_millis(250));
        assert!(query_ms("status lumatrack position").unwrap() > 0);
        audio.sync(&root.0, false, &clip, false);
        assert!(!audio.playing);
        assert_eq!(audio.length_ms, None);
    }

    #[test]
    fn audio_unicode_path_and_short_wav_resume() {
        let root = TempDir::new("audio 洛琪希 ロキシー");
        write_wav(&root.0.join("Mine.wav"), 500);
        let mut clip = Clip::open(Path::new("Moonrise.luma")).unwrap();
        clip.tick = clip.fps * 5;
        let mut audio = Audio {
            enabled: true,
            ..Default::default()
        };
        // Resume past end of 500 ms WAV must not disable audio.
        audio.sync(&root.0, true, &clip, false);
        assert!(audio.enabled);
        assert!(audio.playing);
        // Loop wrap restarts cleanly from 0.
        clip.tick = 0;
        audio.sync(&root.0, true, &clip, true);
        assert!(audio.enabled);
        assert!(audio.playing);
        audio.stop();
        assert!(!audio.playing);
    }

    #[test]
    fn audio_missing_wav_disables_cleanly() {
        let root = TempDir::new("audio-missing");
        let clip = Clip::open(Path::new("Moonrise.luma")).unwrap();
        let mut audio = Audio {
            enabled: true,
            ..Default::default()
        };
        audio.sync(&root.0, true, &clip, false);
        assert!(!audio.enabled);
        assert!(!audio.playing);
    }

    #[test]
    fn mci_command_strips_verbatim_and_rejects_bad_chars() {
        let cmd = build_open_command(Path::new(r"\\?\C:\Users\Test 洛琪希\Mine.wav")).unwrap();
        let s = String::from_utf16(&cmd[..cmd.len() - 1]).unwrap();
        assert_eq!(
            s,
            r#"open "C:\Users\Test 洛琪希\Mine.wav" type waveaudio alias lumatrack"#
        );
        let unc = build_open_command(Path::new(r"\\?\UNC\server\share\Mine.wav")).unwrap();
        let su = String::from_utf16(&unc[..unc.len() - 1]).unwrap();
        assert_eq!(
            su,
            r#"open "\\server\share\Mine.wav" type waveaudio alias lumatrack"#
        );
        assert!(build_open_command(Path::new("C:\\bad\"path\\Mine.wav")).is_none());
        assert!(build_open_command(Path::new("C:\\bad\npath\\Mine.wav")).is_none());
        assert!(build_open_command(Path::new("")).is_none());
    }
}
