//! Look up only the signed-in account's existing local Steam avatar.
use crate::{
    image_util::{decode_file_to_thumbnail, OwnedBitmap},
    theme::to_wide,
};
use windows_sys::Win32::System::Registry::*;

fn matching_id<'a>(users: &'a str, account: &str) -> Option<&'a str> {
    let mut id = None;
    for line in users.lines() {
        let mut fields = line.trim().split('"');
        if line.trim() == "}" {
            id = None;
        }
        let Some(key) = fields.nth(1) else { continue };
        if key.len() == 17 && key.bytes().all(|c| c.is_ascii_digit()) {
            id = Some(key);
        }
        if key.eq_ignore_ascii_case("AccountName")
            && fields
                .nth(1)
                .is_some_and(|s| s.eq_ignore_ascii_case(account))
        {
            return id;
        }
    }
    None
}
pub fn load(user: Option<&str>) -> Option<OwnedBitmap> {
    let user = user?;
    let mut buf = [0u16; 1024];
    let mut len = std::mem::size_of_val(&buf) as u32;
    if unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            to_wide(r"Software\Valve\Steam").as_ptr(),
            to_wide("SteamPath").as_ptr(),
            RRF_RT_REG_SZ,
            std::ptr::null_mut(),
            buf.as_mut_ptr().cast(),
            &mut len,
        )
    } != 0
    {
        return None;
    }
    let dir = std::path::PathBuf::from(
        String::from_utf16(&buf[..buf.iter().position(|&v| v == 0)?]).ok()?,
    )
    .join("config");
    let users = std::fs::read_to_string(dir.join("loginusers.vdf")).ok()?;
    let id = matching_id(&users, user)?;
    decode_file_to_thumbnail(
        &dir.join("avatarcache").join(format!("{id}.png")),
        56,
        56,
        0xff191a1c,
    )
}

#[test]
fn matches_only_the_signed_in_user() {
    let data="\"76561198000000001\"\n{\n\"AccountName\" \"one\"\n}\n\"76561198000000002\"\n{\n\"AccountName\" \"Two\"\n}";
    assert_eq!(matching_id(data, "two"), Some("76561198000000002"));
    assert!(matching_id(data, "other").is_none());
}
