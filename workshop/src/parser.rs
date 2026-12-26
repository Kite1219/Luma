pub const WALLPAPER_ENGINE_APP_ID: &str = "431960";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedWorkshopRef {
    pub item_id: String,
    pub app_id: Option<String>,
}

/// Parses a Steam Workshop URL, WorkshopFetch URL, steam:// URL, SteamCMD command,
/// or plain numeric Workshop item ID.
pub fn parse_workshop_input(raw: &str) -> Option<ParsedWorkshopRef> {
    let input = raw.trim();
    if input.is_empty() {
        return None;
    }

    // Bare numeric ID: e.g. "3858751456"
    if input.len() >= 5 && input.len() <= 16 && input.bytes().all(|b| b.is_ascii_digit()) {
        return Some(ParsedWorkshopRef {
            item_id: input.to_string(),
            app_id: None,
        });
    }

    let lower = input.to_ascii_lowercase();

    // SteamCMD command: "workshop_download_item 431960 3858751456"
    if let Some(pos) = lower.find("workshop_download_item") {
        let rest = &input[pos + "workshop_download_item".len()..];
        let nums: Vec<&str> = rest
            .split(|c: char| !c.is_ascii_digit())
            .filter(|s| !s.is_empty())
            .collect();
        if nums.len() >= 2 && nums[1].len() >= 5 {
            return Some(ParsedWorkshopRef {
                app_id: Some(nums[0].to_string()),
                item_id: nums[1].to_string(),
            });
        }
    }

    // Optional appid query param anywhere in URL
    let app_id = extract_query_param(input, "appid")
        .filter(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()));

    // Standard Steam URLs: ?id=3858751456 or &id=3858751456
    if let Some(id) = extract_query_param(input, "id") {
        if is_valid_id(&id) {
            return Some(ParsedWorkshopRef {
                item_id: id,
                app_id,
            });
        }
    }

    // WorkshopFetch URLs: workshopfetch.com/download/3858751456
    if let Some(id) = extract_after_marker(&lower, input, "/download/") {
        return Some(ParsedWorkshopRef {
            item_id: id,
            app_id,
        });
    }

    // Steam protocol URL: steam://url/CommunityFilePage/3858751456
    if let Some(id) = extract_after_marker(&lower, input, "communityfilepage/") {
        return Some(ParsedWorkshopRef {
            item_id: id,
            app_id,
        });
    }

    // Fallback: any URL path segment that looks like a Workshop ID (7..=16 digits)
    // only if input looks like a URL
    if lower.contains("steamcommunity") || lower.contains("workshop") || lower.contains("http") {
        for part in input.split(['/', '?', '&', '=', '#', ' ']) {
            if part.len() >= 7 && part.len() <= 16 && part.bytes().all(|b| b.is_ascii_digit()) {
                return Some(ParsedWorkshopRef {
                    item_id: part.to_string(),
                    app_id,
                });
            }
        }
    }

    None
}

fn is_valid_id(s: &str) -> bool {
    (5..=16).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_digit())
}

fn extract_after_marker(lower: &str, original: &str, marker: &str) -> Option<String> {
    let idx = lower.find(marker)?;
    let tail = &original[idx + marker.len()..];
    let digits: String = tail.chars().take_while(|c| c.is_ascii_digit()).collect();
    if is_valid_id(&digits) {
        Some(digits)
    } else {
        None
    }
}

fn extract_query_param(url: &str, key: &str) -> Option<String> {
    let query_start = url.find('?')?;
    let query = &url[query_start + 1..];
    let query = query.split('#').next().unwrap_or(query);
    for pair in query.split('&') {
        let mut parts = pair.splitn(2, '=');
        let k = parts.next()?.trim();
        let v = parts.next()?.trim();
        if k.eq_ignore_ascii_case(key) {
            let digits: String = v.chars().take_while(|c| c.is_ascii_digit()).collect();
            if !digits.is_empty() {
                return Some(digits);
            }
        }
    }
    None
}

/// Produces a Windows-safe folder name matching the exact wallpaper title
/// while preserving Unicode letters (e.g. CJK), spaces, and safe punctuation.
pub fn sanitize_exact_title(title: &str, fallback_id: &str) -> String {
    let mut cleaned = String::with_capacity(title.len().min(128));
    let mut last_space = false;

    for ch in title.chars() {
        let mapped = match ch {
            '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*' => ' ',
            c if c.is_control() => ' ',
            c => c,
        };
        if mapped.is_whitespace() {
            if !cleaned.is_empty() && !last_space {
                cleaned.push(' ');
                last_space = true;
            }
        } else {
            cleaned.push(mapped);
            last_space = false;
        }
    }

    let mut trimmed = cleaned
        .trim_matches(|c: char| c == ' ' || c == '.')
        .to_string();
    if trimmed.chars().count() > 110 {
        trimmed = trimmed.chars().take(110).collect();
        trimmed = trimmed
            .trim_matches(|c: char| c == ' ' || c == '.')
            .to_string();
    }

    if trimmed.is_empty() {
        return fallback_id.to_string();
    }

    let upper = trimmed.to_ascii_uppercase();
    let is_reserved = matches!(
        upper.as_str(),
        "CON"
            | "PRN"
            | "AUX"
            | "NUL"
            | "COM1"
            | "COM2"
            | "COM3"
            | "COM4"
            | "COM5"
            | "COM6"
            | "COM7"
            | "COM8"
            | "COM9"
            | "LPT1"
            | "LPT2"
            | "LPT3"
            | "LPT4"
            | "LPT5"
            | "LPT6"
            | "LPT7"
            | "LPT8"
            | "LPT9"
    );

    if is_reserved {
        format!("{trimmed} ({fallback_id})")
    } else {
        trimmed
    }
}

/// Produces a Windows-safe directory name with the Workshop ID appended.
pub fn sanitize_folder_name(title: &str, item_id: &str) -> String {
    let base = sanitize_exact_title(title, item_id);
    if base == item_id {
        return item_id.to_string();
    }
    let short: String = if base.chars().count() > 64 {
        base.chars()
            .take(64)
            .collect::<String>()
            .trim_matches(|c: char| c == ' ' || c == '.')
            .to_string()
    } else {
        base
    };
    if short.is_empty() {
        item_id.to_string()
    } else {
        format!("{short} ({item_id})")
    }
}

pub fn format_compact_count(n: u64) -> String {
    if n >= 1_000_000 {
        format!("{:.1}M", n as f64 / 1_000_000.0)
    } else if n >= 1_000 {
        format!("{:.1}K", n as f64 / 1_000.0)
    } else {
        n.to_string()
    }
}

pub fn url_encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char);
            }
            b' ' => out.push('+'),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

pub fn format_bytes(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = 1024.0 * 1024.0;
    const GB: f64 = 1024.0 * 1024.0 * 1024.0;
    let b = bytes as f64;
    if b >= GB {
        format!("{:.2} GB", b / GB)
    } else if b >= MB {
        format!("{:.1} MB", b / MB)
    } else if b >= KB {
        format!("{:.0} KB", b / KB)
    } else {
        format!("{bytes} B")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_various_workshop_formats() {
        assert_eq!(
            parse_workshop_input("3858751456"),
            Some(ParsedWorkshopRef {
                item_id: "3858751456".into(),
                app_id: None
            })
        );
        assert_eq!(
            parse_workshop_input(
                "https://steamcommunity.com/sharedfiles/filedetails/?id=3858751456"
            ),
            Some(ParsedWorkshopRef {
                item_id: "3858751456".into(),
                app_id: None
            })
        );
        assert_eq!(
            parse_workshop_input(
                "https://steamcommunity.com/workshop/filedetails/?id=3858751456&searchtext=ashley"
            ),
            Some(ParsedWorkshopRef {
                item_id: "3858751456".into(),
                app_id: None
            })
        );
        assert_eq!(
            parse_workshop_input("https://workshopfetch.com/download/3858751456"),
            Some(ParsedWorkshopRef {
                item_id: "3858751456".into(),
                app_id: None
            })
        );
        assert_eq!(
            parse_workshop_input("steam://url/CommunityFilePage/3858751456"),
            Some(ParsedWorkshopRef {
                item_id: "3858751456".into(),
                app_id: None
            })
        );
        assert_eq!(
            parse_workshop_input("workshop_download_item 431960 3858751456"),
            Some(ParsedWorkshopRef {
                item_id: "3858751456".into(),
                app_id: Some("431960".into())
            })
        );
        assert_eq!(
            parse_workshop_input(
                "https://steamcommunity.com/sharedfiles/filedetails/?appid=431960&id=3858751456"
            ),
            Some(ParsedWorkshopRef {
                item_id: "3858751456".into(),
                app_id: Some("431960".into())
            })
        );
        assert_eq!(parse_workshop_input("not a workshop link"), None);
        assert_eq!(parse_workshop_input("123"), None);
    }

    #[test]
    fn sanitizes_unicode_and_illegal_chars() {
        let name = sanitize_folder_name(
            "厄什栗與灰姑娘 Ashley & Cinderella: Two Sides | 4K/60FPS...",
            "3858751456",
        );
        assert!(!name.contains(':'));
        assert!(!name.contains('|'));
        assert!(!name.contains('/'));
        assert!(name.ends_with("(3858751456)"));
        assert!(name.contains("厄什栗與灰姑娘"));
        assert_eq!(sanitize_folder_name("///:::", "12345"), "12345");
        assert_eq!(
            sanitize_exact_title("鸣潮-绯雪 不见春拔刀", "3717016578"),
            "鸣潮-绯雪 不见春拔刀"
        );
        assert_eq!(sanitize_exact_title("CON", "99999"), "CON (99999)");
        assert_eq!(
            sanitize_exact_title("Cool: Wallpaper | 4K/60...", "12345"),
            "Cool Wallpaper 4K 60"
        );
    }

    #[test]
    fn encodes_urls_and_counts() {
        assert_eq!(url_encode("3840 x 2160"), "3840+x+2160");
        assert_eq!(format_compact_count(850), "850");
        assert_eq!(format_compact_count(2120), "2.1K");
        assert_eq!(format_compact_count(2_731_875), "2.7M");
    }

    #[test]
    fn formats_sizes() {
        assert_eq!(format_bytes(512), "512 B");
        assert_eq!(format_bytes(2048), "2 KB");
        assert_eq!(format_bytes(103_923_193), "99.1 MB");
        assert_eq!(format_bytes(2_147_483_648), "2.00 GB");
    }
}
