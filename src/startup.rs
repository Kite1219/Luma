use std::path::Path;
use std::ptr::null_mut;
use windows_sys::core::w;
use windows_sys::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS};
use windows_sys::Win32::System::Registry::{
    RegCloseKey, RegDeleteValueW, RegOpenKeyExW, RegQueryValueExW, RegSetValueExW, HKEY,
    HKEY_CURRENT_USER, KEY_QUERY_VALUE, KEY_SET_VALUE, REG_SZ,
};

const RUN_KEY: *const u16 = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run");
const VALUE_NAME: *const u16 = w!("Luma");

pub fn command_for(exe: &Path) -> String {
    format!("\"{}\" --tray", exe.display())
}

pub fn matches_exe(reg_value: &str, exe: &Path) -> bool {
    reg_value.trim().eq_ignore_ascii_case(&command_for(exe))
}

pub unsafe fn is_enabled(exe: &Path) -> bool {
    let mut key: HKEY = null_mut();
    if RegOpenKeyExW(HKEY_CURRENT_USER, RUN_KEY, 0, KEY_QUERY_VALUE, &mut key) != ERROR_SUCCESS {
        return false;
    }
    let mut kind = 0u32;
    let mut bytes = 0u32;
    let ok = RegQueryValueExW(
        key,
        VALUE_NAME,
        null_mut(),
        &mut kind,
        null_mut(),
        &mut bytes,
    ) == ERROR_SUCCESS
        && kind == REG_SZ
        && bytes >= 2
        && bytes <= 65536;
    let matched = if ok {
        let mut buf = vec![0u16; (bytes as usize + 1) / 2];
        let mut read_bytes = bytes;
        if RegQueryValueExW(
            key,
            VALUE_NAME,
            null_mut(),
            &mut kind,
            buf.as_mut_ptr().cast(),
            &mut read_bytes,
        ) == ERROR_SUCCESS
            && kind == REG_SZ
        {
            let len = (read_bytes as usize / 2).min(buf.len());
            let slice = &buf[..len];
            let trimmed = match slice.iter().position(|&c| c == 0) {
                Some(i) => &slice[..i],
                None => slice,
            };
            String::from_utf16(trimmed).is_ok_and(|s| matches_exe(&s, exe))
        } else {
            false
        }
    } else {
        false
    };
    RegCloseKey(key);
    matched
}

pub unsafe fn set_enabled(exe: &Path, enable: bool) -> bool {
    let mut key: HKEY = null_mut();
    if RegOpenKeyExW(HKEY_CURRENT_USER, RUN_KEY, 0, KEY_SET_VALUE, &mut key) != ERROR_SUCCESS {
        return false;
    }
    let status = if enable {
        let value: Vec<u16> = command_for(exe).encode_utf16().chain([0]).collect();
        RegSetValueExW(
            key,
            VALUE_NAME,
            0,
            REG_SZ,
            value.as_ptr().cast(),
            (value.len() * 2) as u32,
        )
    } else {
        let s = RegDeleteValueW(key, VALUE_NAME);
        if s == ERROR_FILE_NOT_FOUND {
            ERROR_SUCCESS
        } else {
            s
        }
    };
    RegCloseKey(key);
    status == ERROR_SUCCESS
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn command_quotes_exe_with_spaces_and_tray_flag() {
        let exe = Path::new(r"C:\Users\Kiet\My Apps\Luma\Luma.exe");
        assert_eq!(
            command_for(exe),
            r#""C:\Users\Kiet\My Apps\Luma\Luma.exe" --tray"#
        );
    }

    #[test]
    fn matches_exe_is_case_insensitive_and_rejects_stale_path() {
        let exe = Path::new(r"C:\Users\Kiet\Desktop\codex-projects\Luma\Luma.exe");
        assert!(matches_exe(
            r#"  "c:\users\kiet\desktop\codex-projects\luma\luma.exe" --tray "#,
            exe
        ));
        assert!(!matches_exe(
            r#""C:\Users\Kiet\Desktop\codex-projects\Drift\Luma.exe" --tray"#,
            exe
        ));
    }
}
