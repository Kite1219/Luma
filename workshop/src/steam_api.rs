use serde::Deserialize;
use std::ffi::c_void;
use std::fs::File;
use std::io::Write;
use std::path::Path;
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicBool, Ordering};
use windows_sys::Win32::Networking::WinHttp::{
    WinHttpCloseHandle, WinHttpConnect, WinHttpOpen, WinHttpOpenRequest, WinHttpQueryDataAvailable,
    WinHttpQueryHeaders, WinHttpReadData, WinHttpReceiveResponse, WinHttpSendRequest,
    WinHttpSetTimeouts, WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, WINHTTP_FLAG_SECURE,
    WINHTTP_QUERY_CONTENT_LENGTH, WINHTTP_QUERY_FLAG_NUMBER, WINHTTP_QUERY_STATUS_CODE,
};

#[derive(Debug, Clone)]
pub struct WorkshopMetadata {
    pub item_id: String,
    pub title: String,
    pub app_id: String,
    pub file_size: u64,
    pub preview_url: String,
    pub description: String,
    pub tags: Vec<String>,
}

#[derive(Debug, Deserialize)]
struct ApiResponse {
    response: ApiResponseBody,
}

#[derive(Debug, Deserialize)]
struct ApiResponseBody {
    #[serde(default)]
    publishedfiledetails: Vec<PublishedFileDetail>,
}

#[derive(Debug, Deserialize)]
struct PublishedFileDetail {
    result: i32,
    #[serde(default)]
    title: String,
    #[serde(default)]
    consumer_app_id: Option<serde_json::Value>,
    #[serde(default)]
    file_size: Option<serde_json::Value>,
    #[serde(default)]
    preview_url: String,
    #[serde(default)]
    description: String,
    #[serde(default)]
    tags: Vec<TagItem>,
}

#[derive(Debug, Deserialize)]
struct TagItem {
    #[serde(default)]
    tag: String,
}

struct InternetHandle(*mut c_void);

impl Drop for InternetHandle {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                WinHttpCloseHandle(self.0);
            }
        }
    }
}

fn to_wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

struct ParsedUrl {
    is_https: bool,
    host: String,
    port: u16,
    path_and_query: String,
}

fn split_url(url: &str) -> Result<ParsedUrl, String> {
    let (is_https, rest) = if let Some(r) = url.strip_prefix("https://") {
        (true, r)
    } else if let Some(r) = url.strip_prefix("http://") {
        (false, r)
    } else {
        return Err(format!("Unsupported URL scheme: {url}"));
    };

    let (authority, path_and_query) = match rest.find('/') {
        Some(idx) => (&rest[..idx], rest[idx..].to_string()),
        None => (rest, "/".to_string()),
    };

    let (host, port) = if let Some(colon) = authority.rfind(':') {
        let h = &authority[..colon];
        let p = authority[colon + 1..]
            .parse::<u16>()
            .unwrap_or(if is_https { 443 } else { 80 });
        (h.to_string(), p)
    } else {
        (authority.to_string(), if is_https { 443 } else { 80 })
    };

    if host.is_empty() {
        return Err("URL missing host".to_string());
    }

    Ok(ParsedUrl {
        is_https,
        host,
        port,
        path_and_query,
    })
}

fn open_session() -> Result<InternetHandle, String> {
    let ua = to_wide("WallpaperWorkshopLite/0.1");
    let h = unsafe {
        WinHttpOpen(
            ua.as_ptr(),
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            null(),
            null(),
            0,
        )
    };
    if h.is_null() {
        let err = unsafe { windows_sys::Win32::Foundation::GetLastError() };
        return Err(format!("WinHttpOpen failed (error {err})"));
    }
    unsafe {
        WinHttpSetTimeouts(h, 10_000, 15_000, 15_000, 60_000);
    }
    Ok(InternetHandle(h))
}

fn query_status_code(req: *mut c_void) -> u32 {
    let mut code: u32 = 0;
    let mut size: u32 = std::mem::size_of::<u32>() as u32;
    let ok = unsafe {
        WinHttpQueryHeaders(
            req,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            null(),
            &mut code as *mut u32 as *mut c_void,
            &mut size,
            null_mut(),
        )
    };
    if ok != 0 {
        code
    } else {
        0
    }
}

fn query_content_length(req: *mut c_void) -> u64 {
    let mut buf = [0u16; 32];
    let mut size = (buf.len() * 2) as u32;
    let ok = unsafe {
        WinHttpQueryHeaders(
            req,
            WINHTTP_QUERY_CONTENT_LENGTH,
            null(),
            buf.as_mut_ptr() as *mut c_void,
            &mut size,
            null_mut(),
        )
    };
    if ok == 0 {
        return 0;
    }
    let len = (size as usize / 2).min(buf.len());
    String::from_utf16_lossy(&buf[..len])
        .trim_end_matches('\0')
        .trim()
        .parse::<u64>()
        .unwrap_or(0)
}

fn val_to_u64(v: Option<serde_json::Value>) -> u64 {
    match v {
        Some(serde_json::Value::Number(n)) => n.as_u64().unwrap_or(0),
        Some(serde_json::Value::String(s)) => s.trim().parse::<u64>().unwrap_or(0),
        _ => 0,
    }
}

fn val_to_string(v: Option<serde_json::Value>) -> String {
    match v {
        Some(serde_json::Value::Number(n)) => n.to_string(),
        Some(serde_json::Value::String(s)) => s.trim().to_string(),
        _ => String::new(),
    }
}

pub fn fetch_workshop_details(item_id: &str) -> Result<WorkshopMetadata, String> {
    let session = open_session()?;
    let host = to_wide("api.steampowered.com");
    let conn = unsafe { WinHttpConnect(session.0, host.as_ptr(), 443, 0) };
    if conn.is_null() {
        return Err("Could not connect to api.steampowered.com".into());
    }
    let _conn = InternetHandle(conn);

    let verb = to_wide("POST");
    let path = to_wide("/ISteamRemoteStorage/GetPublishedFileDetails/v1/");
    let req = unsafe {
        WinHttpOpenRequest(
            _conn.0,
            verb.as_ptr(),
            path.as_ptr(),
            null(),
            null(),
            null(),
            WINHTTP_FLAG_SECURE,
        )
    };
    if req.is_null() {
        return Err("Failed to create Steam API request".into());
    }
    let _req = InternetHandle(req);

    let body = format!("itemcount=1&publishedfileids%5B0%5D={item_id}");
    let headers = to_wide("Content-Type: application/x-www-form-urlencoded\r\n");

    let sent = unsafe {
        WinHttpSendRequest(
            _req.0,
            headers.as_ptr(),
            headers.len().saturating_sub(1) as u32,
            body.as_ptr() as *const c_void,
            body.len() as u32,
            body.len() as u32,
            0,
        )
    };
    if sent == 0 {
        let err = unsafe { windows_sys::Win32::Foundation::GetLastError() };
        return Err(format!("Steam API request failed (WinHTTP error {err})"));
    }
    if unsafe { WinHttpReceiveResponse(_req.0, null_mut()) } == 0 {
        let err = unsafe { windows_sys::Win32::Foundation::GetLastError() };
        return Err(format!("Steam API response failed (WinHTTP error {err})"));
    }

    let status = query_status_code(_req.0);
    if status != 200 {
        return Err(format!("Steam API returned HTTP {status}"));
    }

    let bytes = read_all_bytes(_req.0, 2 * 1024 * 1024)?;
    let parsed: ApiResponse =
        serde_json::from_slice(&bytes).map_err(|e| format!("Invalid Steam API response: {e}"))?;
    let detail = parsed
        .response
        .publishedfiledetails
        .into_iter()
        .next()
        .ok_or_else(|| "Steam API returned no details for this item".to_string())?;

    if detail.result != 1 {
        return Err(match detail.result {
            9 => format!("Workshop item {item_id} was not found or has been removed."),
            15 => format!("Workshop item {item_id} is private or requires access permission."),
            _ => format!(
                "Steam returned error code {} for item {item_id}.",
                detail.result
            ),
        });
    }

    let app_id = {
        let raw = val_to_string(detail.consumer_app_id);
        if raw.is_empty() || raw == "0" {
            crate::parser::WALLPAPER_ENGINE_APP_ID.to_string()
        } else {
            raw
        }
    };

    Ok(WorkshopMetadata {
        item_id: item_id.to_string(),
        title: if detail.title.trim().is_empty() {
            format!("Workshop Item {item_id}")
        } else {
            detail.title.trim().to_string()
        },
        app_id,
        file_size: val_to_u64(detail.file_size),
        preview_url: detail.preview_url,
        description: clean_bbcode(&detail.description),
        tags: detail
            .tags
            .into_iter()
            .map(|t| t.tag)
            .filter(|s| !s.is_empty())
            .collect(),
    })
}

fn read_all_bytes(req: *mut c_void, max_bytes: usize) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    loop {
        let mut avail: u32 = 0;
        if unsafe { WinHttpQueryDataAvailable(req, &mut avail) } == 0 {
            let err = unsafe { windows_sys::Win32::Foundation::GetLastError() };
            return Err(format!("Network read failed (WinHTTP error {err})"));
        }
        if avail == 0 {
            break;
        }
        if out.len().saturating_add(avail as usize) > max_bytes {
            return Err("Response exceeded maximum allowed size".into());
        }
        let start = out.len();
        out.resize(start + avail as usize, 0);
        let mut read: u32 = 0;
        if unsafe {
            WinHttpReadData(
                req,
                out[start..].as_mut_ptr() as *mut c_void,
                avail,
                &mut read,
            )
        } == 0
        {
            let err = unsafe { windows_sys::Win32::Foundation::GetLastError() };
            return Err(format!("Network read failed (WinHTTP error {err})"));
        }
        out.truncate(start + read as usize);
    }
    Ok(out)
}

pub fn download_bytes(url: &str, max_bytes: usize) -> Result<Vec<u8>, String> {
    download_bytes_with_ua(url, max_bytes, "WallpaperWorkshopLite/0.1")
}

pub fn download_bytes_with_ua(
    url: &str,
    max_bytes: usize,
    user_agent: &str,
) -> Result<Vec<u8>, String> {
    let parsed = split_url(url)?;
    let ua_w = to_wide(user_agent);
    let h = unsafe {
        WinHttpOpen(
            ua_w.as_ptr(),
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            null(),
            null(),
            0,
        )
    };
    if h.is_null() {
        let err = unsafe { windows_sys::Win32::Foundation::GetLastError() };
        return Err(format!("WinHttpOpen failed (error {err})"));
    }
    unsafe {
        WinHttpSetTimeouts(h, 10_000, 15_000, 20_000, 60_000);
    }
    let session = InternetHandle(h);
    let host_w = to_wide(&parsed.host);
    let conn = unsafe { WinHttpConnect(session.0, host_w.as_ptr(), parsed.port, 0) };
    if conn.is_null() {
        return Err("Failed to connect to host".into());
    }
    let _conn = InternetHandle(conn);

    let verb = to_wide("GET");
    let path_w = to_wide(&parsed.path_and_query);
    let flags = if parsed.is_https {
        WINHTTP_FLAG_SECURE
    } else {
        0
    };
    let req = unsafe {
        WinHttpOpenRequest(
            _conn.0,
            verb.as_ptr(),
            path_w.as_ptr(),
            null(),
            null(),
            null(),
            flags,
        )
    };
    if req.is_null() {
        return Err("Failed to create request".into());
    }
    let _req = InternetHandle(req);

    if unsafe { WinHttpSendRequest(_req.0, null(), 0, null(), 0, 0, 0) } == 0 {
        return Err("Request failed".into());
    }
    if unsafe { WinHttpReceiveResponse(_req.0, null_mut()) } == 0 {
        return Err("Response failed".into());
    }
    let status = query_status_code(_req.0);
    if status != 200 {
        return Err(format!("Server returned HTTP {status}"));
    }
    read_all_bytes(_req.0, max_bytes)
}

pub fn download_file_with_progress<F>(
    url: &str,
    dest: &Path,
    cancel: &AtomicBool,
    mut on_progress: F,
) -> Result<(), String>
where
    F: FnMut(u64, u64),
{
    let parsed = split_url(url)?;
    let session = open_session()?;
    let host_w = to_wide(&parsed.host);
    let conn = unsafe { WinHttpConnect(session.0, host_w.as_ptr(), parsed.port, 0) };
    if conn.is_null() {
        return Err(format!("Could not connect to {}", parsed.host));
    }
    let _conn = InternetHandle(conn);

    let verb = to_wide("GET");
    let path_w = to_wide(&parsed.path_and_query);
    let flags = if parsed.is_https {
        WINHTTP_FLAG_SECURE
    } else {
        0
    };
    let req = unsafe {
        WinHttpOpenRequest(
            _conn.0,
            verb.as_ptr(),
            path_w.as_ptr(),
            null(),
            null(),
            null(),
            flags,
        )
    };
    if req.is_null() {
        return Err("Failed to create download request".into());
    }
    let _req = InternetHandle(req);

    if unsafe { WinHttpSendRequest(_req.0, null(), 0, null(), 0, 0, 0) } == 0 {
        let err = unsafe { windows_sys::Win32::Foundation::GetLastError() };
        return Err(format!("Download request failed (WinHTTP error {err})"));
    }
    if unsafe { WinHttpReceiveResponse(_req.0, null_mut()) } == 0 {
        let err = unsafe { windows_sys::Win32::Foundation::GetLastError() };
        return Err(format!("Download response failed (WinHTTP error {err})"));
    }
    let status = query_status_code(_req.0);
    if status != 200 {
        return Err(format!("Server returned HTTP {status}"));
    }

    let total = query_content_length(_req.0);
    if let Some(parent) = dest.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("Failed to create directory: {e}"))?;
    }
    let mut file =
        File::create(dest).map_err(|e| format!("Failed to create '{}': {e}", dest.display()))?;
    let mut downloaded = 0u64;
    let mut buf = vec![0u8; 64 * 1024];

    loop {
        if cancel.load(Ordering::Relaxed) {
            drop(file);
            let _ = std::fs::remove_file(dest);
            return Err("Cancelled".into());
        }
        let mut read: u32 = 0;
        let ok = unsafe {
            WinHttpReadData(
                _req.0,
                buf.as_mut_ptr() as *mut c_void,
                buf.len() as u32,
                &mut read,
            )
        };
        if ok == 0 {
            let err = unsafe { windows_sys::Win32::Foundation::GetLastError() };
            drop(file);
            let _ = std::fs::remove_file(dest);
            return Err(format!("Download interrupted (WinHTTP error {err})"));
        }
        if read == 0 {
            break;
        }
        file.write_all(&buf[..read as usize])
            .map_err(|e| format!("Disk write error: {e}"))?;
        downloaded += read as u64;
        on_progress(downloaded, total);
    }

    file.flush().map_err(|e| format!("Disk flush error: {e}"))?;
    Ok(())
}

/// Strips simple Steam BBCode tags for cleaner preview card display.
fn clean_bbcode(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut in_tag = false;
    for ch in input.chars() {
        match ch {
            '[' => in_tag = true,
            ']' if in_tag => in_tag = false,
            _ if !in_tag => out.push(ch),
            _ => {}
        }
    }
    out.lines()
        .map(|l| l.trim())
        .filter(|l| !l.is_empty())
        .collect::<Vec<_>>()
        .join("  ")
}
