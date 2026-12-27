//! Only the foreground sign-in dialog drives SteamCMD. No transcript is retained.
use std::{
    io::{self, Read, Write},
    os::windows::{
        ffi::OsStrExt,
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
    },
    path::Path,
    ptr::{null, null_mut},
    sync::mpsc::{self, Receiver},
    time::{Duration, Instant},
};
use windows_sys::Win32::System::{Console::*, Threading::*};

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Step {
    Password,
    Guard,
    Approve,
    Done,
    Failed(&'static str),
}
struct Terminal(HPCON);
impl Drop for Terminal {
    fn drop(&mut self) {
        unsafe { ClosePseudoConsole(self.0) }
    }
}
pub struct Login {
    pub user: String,
    child: OwnedHandle,
    input: io::PipeWriter,
    _terminal: Terminal,
    events: Receiver<Step>,
    started: Instant,
    success: bool,
    exited: Option<Instant>,
}
impl Drop for Login {
    fn drop(&mut self) {
        unsafe {
            if WaitForSingleObject(self.child.as_raw_handle(), 0) == 258 {
                TerminateProcess(self.child.as_raw_handle(), 1);
            }
        }
    }
}
pub fn valid_user(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 64
        && !s.starts_with('-')
        && !s.eq_ignore_ascii_case("anonymous")
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_.-@".contains(&b))
}
fn classify(s: &str) -> Option<Step> {
    let lower = s.to_ascii_lowercase();
    let s = lower.as_str();
    if s.contains("invalid password") || s.contains("invalidpassword") {
        Some(Step::Failed(
            "Steam rejected that account or password. Please try again.",
        ))
    } else if s.contains("rate limit") || s.contains("too many") {
        Some(Step::Failed(
            "Steam is limiting sign-ins. Wait a while before trying again.",
        ))
    } else if s.contains("error (") && s.contains(')')
        || s.contains("failed (") && s.contains(')')
        || s.contains("invalid code")
    {
        Some(Step::Failed(
            "Steam couldn't sign you in. Check your details and connection.",
        ))
    } else if s.contains("waiting for user info")
        || s.contains("waiting for client config")
        || s.contains("to steam public...ok")
    {
        Some(Step::Done)
    } else if s.contains("steam guard code:")
        || s.contains("steam guard mobile authenticator code:")
        || s.contains("steam guard auth code:")
        || s.contains("two-factor code:")
        || s.contains("authenticator code:")
        || s.contains("two-factor authentication code:")
        || s.contains("enter the code")
    {
        Some(Step::Guard)
    } else if s.contains("confirm the login")
        || s.contains("waiting for confirmation")
        || s.contains("confirm login")
        || s.contains("check your steam mobile app")
        || s.contains("approve")
        || s.contains("mobile app")
        || s.contains("confirmation on")
    {
        Some(Step::Approve)
    } else if s.contains("password:") {
        Some(Step::Password)
    } else {
        None
    }
}
fn listen(mut output: io::PipeReader, tx: mpsc::Sender<Step>) {
    let mut buf = [0; 1024];
    let mut line = String::new();
    let mut esc = 0;
    while let Ok(n) = output.read(&mut buf) {
        if n == 0 {
            break;
        }
        for &c in &buf[..n] {
            match (esc, c) {
                (_, 27) => {
                    esc = 1;
                    continue;
                }
                (1, b'[') => {
                    esc = 2;
                    continue;
                }
                (1, b']') => {
                    esc = 3;
                    continue;
                }
                (2, 64..=126) | (3, 7) | (1, _) => {
                    esc = 0;
                    continue;
                }
                (2 | 3, _) => continue,
                (_, 10 | 13) => {
                    line.clear();
                    continue;
                }
                (_, 32..=126) => line.push(c as char),
                _ => continue,
            }
            if line.len() > 512 {
                line.drain(..256);
            }
            if c != b' ' {
                if let Some(step) = classify(&line) {
                    line.clear();
                    if tx.send(step).is_err() {
                        return;
                    }
                }
            }
        }
    }
}
impl Login {
    pub fn start(exe: &Path, user: &str) -> io::Result<Self> {
        if !valid_user(user) {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        let (read, input) = io::pipe()?;
        let (output, write) = io::pipe()?;
        let (tx, events) = mpsc::channel();
        std::thread::Builder::new().spawn(move || listen(output, tx))?;
        let mut pc = 0;
        unsafe {
            let hr = CreatePseudoConsole(
                COORD { X: 200, Y: 35 },
                read.as_raw_handle(),
                write.as_raw_handle(),
                0,
                &mut pc,
            );
            if hr < 0 {
                return Err(io::Error::from_raw_os_error(hr));
            }
            let terminal = Terminal(pc);
            let mut len = 0;
            InitializeProcThreadAttributeList(null_mut(), 1, 0, &mut len);
            let mut attrs = vec![0usize; len.div_ceil(size_of::<usize>())];
            let mut si: STARTUPINFOEXW = std::mem::zeroed();
            si.StartupInfo.cb = size_of::<STARTUPINFOEXW>() as _;
            si.lpAttributeList = attrs.as_mut_ptr().cast();
            if InitializeProcThreadAttributeList(si.lpAttributeList, 1, 0, &mut len) == 0 {
                return Err(io::Error::last_os_error());
            }
            let mut pi: PROCESS_INFORMATION = std::mem::zeroed();
            let wide = |p: &Path| p.as_os_str().encode_wide().chain([0]).collect::<Vec<_>>();
            let cmd = format!("steamcmd.exe +login {user} +quit");
            let mut args = cmd.encode_utf16().chain([0]).collect::<Vec<_>>();
            let ok = UpdateProcThreadAttribute(
                si.lpAttributeList,
                0,
                PROC_THREAD_ATTRIBUTE_PSEUDOCONSOLE as usize,
                pc as _,
                size_of::<HPCON>(),
                null_mut(),
                null(),
            ) != 0
                && CreateProcessW(
                    wide(exe).as_ptr(),
                    args.as_mut_ptr(),
                    null(),
                    null(),
                    0,
                    EXTENDED_STARTUPINFO_PRESENT,
                    null(),
                    wide(&crate::steamcmd::steamcmd_root(exe)).as_ptr(),
                    &si.StartupInfo,
                    &mut pi,
                ) != 0;
            let err = io::Error::last_os_error();
            DeleteProcThreadAttributeList(si.lpAttributeList);
            if !ok {
                return Err(err);
            }
            drop(OwnedHandle::from_raw_handle(pi.hThread));
            Ok(Self {
                user: user.into(),
                child: OwnedHandle::from_raw_handle(pi.hProcess),
                input,
                _terminal: terminal,
                events,
                started: Instant::now(),
                success: false,
                exited: None,
            })
        }
    }
    pub fn submit(&mut self, value: &str) -> io::Result<()> {
        if value.is_empty() || value.chars().any(char::is_control) {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        self.input.write_all(value.as_bytes())?;
        self.input.write_all(b"\r")?;
        self.started = Instant::now();
        Ok(())
    }
    pub fn poll(&mut self) -> Option<Step> {
        while let Ok(step) = self.events.try_recv() {
            if step == Step::Done {
                self.success = true;
            } else {
                return Some(step);
            }
        }
        if unsafe { WaitForSingleObject(self.child.as_raw_handle(), 0) } == 0 {
            if self.success {
                return Some(Step::Done);
            }
            if self.exited.get_or_insert_with(Instant::now).elapsed() > Duration::from_millis(500) {
                return Some(Step::Failed(
                    "Steam closed. If it just updated, try signing in again.",
                ));
            }
        }
        if self.started.elapsed() > Duration::from_secs(180) {
            return Some(Step::Failed("Sign-in timed out. Please try again."));
        }
        None
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn prompts() {
        assert_eq!(classify("password: "), Some(Step::Password));
        assert_eq!(classify("Steam Guard code:"), Some(Step::Guard));
        assert_eq!(
            classify("Please confirm the login in your Steam Mobile App"),
            Some(Step::Approve)
        );
        assert!(matches!(
            classify("ERROR (Invalid Password)"),
            Some(Step::Failed(_))
        ));
        assert_eq!(classify("Loading Steam API...OK"), None);
        assert_eq!(classify("Waiting for user info...OK"), Some(Step::Done));
    }
    #[test]
    fn usernames() {
        assert!(!valid_user("bad +quit"));
        assert!(!valid_user("anonymous"));
        assert!(valid_user("example_123"));
    }

    #[test]
    fn split_prompts_and_control_sequences() {
        let (r, mut w) = io::pipe().unwrap();
        let (tx, rx) = mpsc::channel();
        w.write_all(b"\x1b[31mpass\x1b[0mword: \r\nSteam Guard code: ")
            .unwrap();
        drop(w);
        listen(r, tx);
        assert_eq!(
            rx.into_iter().collect::<Vec<_>>(),
            [Step::Password, Step::Guard]
        );
    }
    #[test]
    #[ignore = "requires a detached Windows GUI process and isolated SteamCMD"]
    fn real_password_prompt() {
        // Run detached from the test runner console, like the Windows GUI binary.
        let exe = std::env::var_os("LUMA_TEST_STEAMCMD").unwrap();
        let mut login = Login::start(Path::new(&exe), "luma_ui_probe_unused").unwrap();
        for _ in 0..150 {
            if let Some(step) = login.poll() {
                assert_eq!(step, Step::Password);
                return;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        panic!("no password prompt")
    }
}
