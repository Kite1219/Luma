use serde_json::Value;

use crate::parser::url_encode;
use crate::steam_api::download_bytes_with_ua;

const BROWSER_UA: &str =
    "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BrowseSort {
    Trend,
    MostRecent,
    TopRated,
    MostSubscribed,
    LastUpdated,
}

impl BrowseSort {
    pub const ALL: &'static [BrowseSort] = &[
        Self::Trend,
        Self::MostRecent,
        Self::TopRated,
        Self::MostSubscribed,
        Self::LastUpdated,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Trend => "Trending",
            Self::MostRecent => "Latest Uploaded",
            Self::TopRated => "Top Rated",
            Self::MostSubscribed => "Most Popular",
            Self::LastUpdated => "Recently Updated",
        }
    }

    pub fn short_label(self) -> &'static str {
        match self {
            Self::Trend => "Trending",
            Self::MostRecent => "Latest",
            Self::TopRated => "Top Rated",
            Self::MostSubscribed => "Popular",
            Self::LastUpdated => "Updated",
        }
    }

    pub fn api_value(self) -> &'static str {
        match self {
            Self::Trend => "trend",
            Self::MostRecent => "mostrecent",
            Self::TopRated => "toprated",
            Self::MostSubscribed => "totaluniquesubscribers",
            Self::LastUpdated => "lastupdated",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BrowseDays {
    Today,
    Week,
    Month,
    Quarter,
    Year,
    AllTime,
}

impl BrowseDays {
    pub const ALL: &'static [BrowseDays] = &[
        Self::Today,
        Self::Week,
        Self::Month,
        Self::Quarter,
        Self::Year,
        Self::AllTime,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Today => "Today",
            Self::Week => "This Week",
            Self::Month => "This Month",
            Self::Quarter => "3 Months",
            Self::Year => "This Year",
            Self::AllTime => "All Time",
        }
    }

    pub fn api_value(self) -> i32 {
        match self {
            Self::Today => 1,
            Self::Week => 7,
            Self::Month => 30,
            Self::Quarter => 90,
            Self::Year => 365,
            Self::AllTime => -1,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BrowseType {
    All,
    Video,
    Scene,
    Web,
    Application,
}

impl BrowseType {
    pub const ALL: &'static [BrowseType] = &[
        Self::All,
        Self::Video,
        Self::Scene,
        Self::Web,
        Self::Application,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::All => "All Types",
            Self::Video => "Video",
            Self::Scene => "Scene",
            Self::Web => "Web",
            Self::Application => "Application",
        }
    }

    pub fn tag(self) -> Option<&'static str> {
        match self {
            Self::All => None,
            Self::Video => Some("Video"),
            Self::Scene => Some("Scene"),
            Self::Web => Some("Web"),
            Self::Application => Some("Application"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BrowseResolution {
    All,
    Res4K,
    Res2K,
    Res1080p,
    Res1200,
    Ultrawide,
    Dual,
}

impl BrowseResolution {
    pub const ALL: &'static [BrowseResolution] = &[
        Self::All,
        Self::Res4K,
        Self::Res2K,
        Self::Res1080p,
        Self::Res1200,
        Self::Ultrawide,
        Self::Dual,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::All => "Any Res",
            Self::Res4K => "4K",
            Self::Res2K => "1440p",
            Self::Res1080p => "1080p",
            Self::Res1200 => "1200p",
            Self::Ultrawide => "Ultrawide",
            Self::Dual => "Dual Monitor",
        }
    }

    pub fn tag(self) -> Option<&'static str> {
        match self {
            Self::All => None,
            Self::Res4K => Some("3840 x 2160"),
            Self::Res2K => Some("2560 x 1440"),
            Self::Res1080p => Some("1920 x 1080"),
            Self::Res1200 => Some("1920 x 1200"),
            Self::Ultrawide => Some("Ultrawide 3440 x 1440"),
            Self::Dual => Some("Dual 3840 x 1080"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BrowseCategory {
    All,
    Anime,
    Game,
    SciFi,
    Fantasy,
    Nature,
    Cyberpunk,
    Abstract,
    Landscape,
    Minimalist,
    Music,
    PixelArt,
    Relaxing,
    Cartoon,
    Vehicles,
    Animal,
    Technology,
}

impl BrowseCategory {
    pub const ALL: &'static [BrowseCategory] = &[
        Self::All,
        Self::Anime,
        Self::Game,
        Self::SciFi,
        Self::Fantasy,
        Self::Nature,
        Self::Cyberpunk,
        Self::Abstract,
        Self::Landscape,
        Self::Minimalist,
        Self::Music,
        Self::PixelArt,
        Self::Relaxing,
        Self::Cartoon,
        Self::Vehicles,
        Self::Animal,
        Self::Technology,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::All => "All Categories",
            Self::Anime => "Anime",
            Self::Game => "Game",
            Self::SciFi => "Sci-Fi",
            Self::Fantasy => "Fantasy",
            Self::Nature => "Nature",
            Self::Cyberpunk => "Cyberpunk",
            Self::Abstract => "Abstract",
            Self::Landscape => "Landscape",
            Self::Minimalist => "Minimalist",
            Self::Music => "Music",
            Self::PixelArt => "Pixel Art",
            Self::Relaxing => "Relaxing",
            Self::Cartoon => "Cartoon",
            Self::Vehicles => "Vehicles",
            Self::Animal => "Animal",
            Self::Technology => "Technology",
        }
    }

    pub fn short_label(self) -> &'static str {
        match self {
            Self::All => "All Tags",
            other => other.label(),
        }
    }

    pub fn tag(self) -> Option<&'static str> {
        match self {
            Self::All => None,
            Self::PixelArt => Some("Pixel art"),
            other => Some(other.label()),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BrowseRating {
    Everyone,
    Questionable,
    All,
}

impl BrowseRating {
    pub const ALL: &'static [BrowseRating] = &[Self::Everyone, Self::Questionable, Self::All];

    pub fn label(self) -> &'static str {
        match self {
            Self::Everyone => "Everyone",
            Self::Questionable => "Questionable",
            Self::All => "All Ratings",
        }
    }

    pub fn tag(self) -> Option<&'static str> {
        match self {
            Self::Everyone => Some("Everyone"),
            Self::Questionable => Some("Questionable"),
            Self::All => None,
        }
    }
}

#[derive(Debug, Clone)]
pub struct BrowseQuery {
    pub search_text: String,
    pub sort: BrowseSort,
    pub days: BrowseDays,
    pub item_type: BrowseType,
    pub resolution: BrowseResolution,
    pub category: BrowseCategory,
    pub rating: BrowseRating,
    pub page: u32,
}

impl Default for BrowseQuery {
    fn default() -> Self {
        Self {
            search_text: String::new(),
            sort: BrowseSort::Trend,
            days: BrowseDays::Week,
            item_type: BrowseType::Video,
            resolution: BrowseResolution::All,
            category: BrowseCategory::All,
            rating: BrowseRating::Everyone,
            page: 1,
        }
    }
}

#[derive(Debug, Clone)]
pub struct BrowseItem {
    pub item_id: String,
    pub title: String,
    pub preview_url: String,
    pub file_size: u64,
    pub tags: Vec<String>,
    pub favorited: u64,
    pub star_rating: u32,
    pub author: String,
    pub views: u64,
    pub votes: u64,
    pub subscriptions: u64,
    pub updated: u64,
}

impl BrowseItem {
    pub fn wallpaper_type(&self) -> &str {
        for t in &self.tags {
            match t.as_str() {
                "Video" => return "VIDEO",
                "Scene" => return "SCENE",
                "Web" => return "WEB",
                "Application" => return "APP",
                _ => {}
            }
        }
        "ITEM"
    }

    pub fn resolution_badge(&self) -> Option<&str> {
        for t in &self.tags {
            match t.as_str() {
                "3840 x 2160" => return Some("4K"),
                "2560 x 1440" => return Some("1440p"),
                "1920 x 1200" => return Some("1200p"),
                "1920 x 1080" => return Some("1080p"),
                "Ultrawide 3440 x 1440" => return Some("UW"),
                "Dual 3840 x 1080" => return Some("Dual"),
                _ => {}
            }
        }
        None
    }

    pub fn thumbnail_url(&self) -> String {
        if self.preview_url.is_empty() {
            return String::new();
        }
        if self.preview_url.contains('?') {
            self.preview_url.clone()
        } else {
            // Avoid letterboxing so our GDI+ aspect-fill cover crop renders edge-to-edge thumbnails
            format!("{}?imw=320&imh=320&ima=fit", self.preview_url)
        }
    }
}

#[derive(Debug, Clone)]
pub struct BrowsePage {
    pub current_page: u32,
    pub total_pages: u32,
    pub total_count: u64,
    pub items: Vec<BrowseItem>,
}

pub fn build_browse_url(app_id: &str, query: &BrowseQuery) -> String {
    let mut url = format!(
        "https://steamcommunity.com/workshop/browse/?appid={}&browsesort={}&section=readytouseitems&actualsort={}&p={}",
        url_encode(app_id),
        query.sort.api_value(),
        query.sort.api_value(),
        query.page.max(1)
    );

    if matches!(query.sort, BrowseSort::Trend | BrowseSort::TopRated) {
        url.push_str(&format!("&days={}", query.days.api_value()));
    }

    let q = query.search_text.trim();
    if !q.is_empty() {
        url.push_str(&format!("&searchtext={}", url_encode(q)));
    }

    for tag in [
        query.item_type.tag(),
        query.resolution.tag(),
        query.category.tag(),
        query.rating.tag(),
    ]
    .into_iter()
    .flatten()
    {
        url.push_str(&format!("&requiredtags%5B%5D={}", url_encode(tag)));
    }

    url
}

pub fn fetch_workshop_browse(app_id: &str, query: &BrowseQuery) -> Result<BrowsePage, String> {
    let url = build_browse_url(app_id, query);
    let bytes = download_bytes_with_ua(&url, 6 * 1024 * 1024, BROWSER_UA)?;
    let html = String::from_utf8_lossy(&bytes);
    parse_workshop_ssr_html(&html)
}

pub fn parse_workshop_ssr_html(html: &str) -> Result<BrowsePage, String> {
    let marker = "id=\"valve-ssr-data\"";
    let marker_pos = html
        .find(marker)
        .ok_or_else(|| "Steam Workshop returned an unexpected page format.".to_string())?;
    let json_start = html[marker_pos..]
        .find('>')
        .map(|i| marker_pos + i + 1)
        .ok_or_else(|| "Steam Workshop SSR data tag malformed.".to_string())?;
    let json_end = html[json_start..]
        .find("</script>")
        .map(|i| json_start + i)
        .ok_or_else(|| "Steam Workshop SSR data end tag missing.".to_string())?;

    let outer: Value = serde_json::from_str(&html[json_start..json_end])
        .map_err(|e| format!("Failed to parse Steam Workshop data: {e}"))?;

    let data_node = find_results_data_node(&outer)
        .ok_or_else(|| "No Workshop results found in Steam response.".to_string())?;

    let current_page = data_node
        .get("current_page")
        .and_then(|v| v.as_u64())
        .unwrap_or(1) as u32;
    let total_pages = data_node
        .get("total_pages")
        .and_then(|v| v.as_u64())
        .unwrap_or(1) as u32;
    let total_count = data_node
        .get("total_count")
        .and_then(|v| v.as_u64())
        .unwrap_or(0);

    let mut items = Vec::new();
    if let Some(arr) = data_node.get("results").and_then(|v| v.as_array()) {
        for raw in arr {
            if raw.get("banned").and_then(|v| v.as_bool()).unwrap_or(false) {
                continue;
            }
            let item_id = json_to_string(raw.get("publishedfileid"));
            if item_id.is_empty() || !item_id.bytes().all(|b| b.is_ascii_digit()) {
                continue;
            }
            let title = json_to_string(raw.get("title"));
            let preview_url = json_to_string(raw.get("preview_url"));
            let file_size = json_to_u64(raw.get("file_size"));
            let favorited = json_to_u64(raw.get("favorited"));
            let star_rating = json_to_u64(raw.get("star_rating")) as u32;
            let tags = raw
                .get("tags")
                .and_then(|v| v.as_array())
                .map(|tarr| {
                    tarr.iter()
                        .filter_map(|t| t.get("tag").and_then(|s| s.as_str()).map(str::to_string))
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default();

            let author = data_node["creator_player_link_details"]
                .as_array()
                .and_then(|a| {
                    a.iter()
                        .find(|v| v["public_data"]["steamid"] == raw["creator"])
                })
                .and_then(|v| v["public_data"]["persona_name"].as_str())
                .unwrap_or("Workshop creator")
                .to_owned();
            items.push(BrowseItem {
                author,
                views: json_to_u64(raw.get("views")),
                votes: json_to_u64(raw.get("total_votes")),
                subscriptions: json_to_u64(raw.get("subscriptions")),
                updated: json_to_u64(raw.get("time_updated")),
                item_id,
                title: if title.is_empty() {
                    "Untitled Wallpaper".to_string()
                } else {
                    title
                },
                preview_url,
                file_size,
                tags,
                favorited,
                star_rating,
            });
        }
    }

    Ok(BrowsePage {
        current_page: current_page.max(1),
        total_pages: total_pages.max(1),
        total_count,
        items,
    })
}

fn find_results_data_node(val: &Value) -> Option<Value> {
    match val {
        Value::Object(map) => {
            if map.get("results").and_then(|v| v.as_array()).is_some()
                && map.contains_key("current_page")
            {
                return Some(val.clone());
            }
            for v in map.values() {
                if let Some(found) = find_results_data_node(v) {
                    return Some(found);
                }
            }
            None
        }
        Value::Array(arr) => {
            for v in arr {
                if let Some(found) = find_results_data_node(v) {
                    return Some(found);
                }
            }
            None
        }
        Value::String(s) => {
            if s.contains("\"current_page\"") && s.contains("\"results\"") {
                if let Ok(inner) = serde_json::from_str::<Value>(s) {
                    return find_results_data_node(&inner);
                }
            }
            None
        }
        _ => None,
    }
}

fn json_to_u64(v: Option<&Value>) -> u64 {
    match v {
        Some(Value::Number(n)) => n.as_u64().unwrap_or(0),
        Some(Value::String(s)) => s.trim().parse::<u64>().unwrap_or(0),
        _ => 0,
    }
}

fn json_to_string(v: Option<&Value>) -> String {
    match v {
        Some(Value::String(s)) => s.trim().to_string(),
        Some(Value::Number(n)) => n.to_string(),
        _ => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_steam_ssr_nested_query_json() {
        let inner = serde_json::json!({
            "queries": [
                {
                    "state": {
                        "data": {
                            "eresult": 1,
                            "current_page": 2,
                            "total_pages": 500,
                            "total_count": 15000,
                            "results": [
                                {
                                    "publishedfileid": "3859639727",
                                    "title": "Test 4K Wallpaper",
                                    "preview_url": "https://images.steamusercontent.com/ugc/1/2/",
                                    "short_description": "Hello",
                                    "file_size": "62284280",
                                    "favorited": 318,
                                    "subscriptions": 5373,
                                    "star_rating": 5,
                                    "total_votes": 80,
                                    "banned": false,
                                    "tags": [{"tag": "Video"}, {"tag": "3840 x 2160"}]
                                }
                            ]
                        }
                    }
                }
            ]
        });
        let outer = serde_json::json!({
            "route": "/workshop/browse",
            "loaderData": inner.to_string()
        });
        let html = format!(
            "<html><script type=\"application/json\" id=\"valve-ssr-data\">{}</script></html>",
            outer
        );
        let page = parse_workshop_ssr_html(&html).expect("should parse");
        assert_eq!(page.current_page, 2);
        assert_eq!(page.total_pages, 500);
        assert_eq!(page.total_count, 15000);
        assert_eq!(page.items.len(), 1);
        assert_eq!(page.items[0].item_id, "3859639727");
        assert_eq!(page.items[0].wallpaper_type(), "VIDEO");
        assert_eq!(page.items[0].resolution_badge(), Some("4K"));
        assert_eq!(page.items[0].file_size, 62_284_280);
    }

    #[test]
    fn builds_filtered_browse_url() {
        let q = BrowseQuery {
            search_text: "genshin impact".into(),
            sort: BrowseSort::TopRated,
            days: BrowseDays::Month,
            item_type: BrowseType::Video,
            resolution: BrowseResolution::Res4K,
            category: BrowseCategory::Anime,
            rating: BrowseRating::Everyone,
            page: 3,
        };
        let url = build_browse_url("431960", &q);
        assert!(url.contains("appid=431960"));
        assert!(url.contains("browsesort=toprated"));
        assert!(url.contains("days=30"));
        assert!(url.contains("p=3"));
        assert!(url.contains("searchtext=genshin+impact"));
        assert!(url.contains("requiredtags%5B%5D=Video"));
        assert!(url.contains("requiredtags%5B%5D=3840+x+2160"));
        assert!(url.contains("requiredtags%5B%5D=Anime"));
        assert!(url.contains("requiredtags%5B%5D=Everyone"));
    }

    #[test]
    fn resolution_badge_covers_all_supported_tags() {
        let mk = |tag: &str| BrowseItem {
            item_id: "1".into(),
            title: "t".into(),
            preview_url: String::new(),
            file_size: 0,
            tags: vec![tag.into()],
            favorited: 0,
            star_rating: 0,
            author: String::new(),
            views: 0,
            votes: 0,
            subscriptions: 0,
            updated: 0,
        };
        assert_eq!(mk("3840 x 2160").resolution_badge(), Some("4K"));
        assert_eq!(mk("2560 x 1440").resolution_badge(), Some("1440p"));
        assert_eq!(mk("1920 x 1200").resolution_badge(), Some("1200p"));
        assert_eq!(mk("1920 x 1080").resolution_badge(), Some("1080p"));
        assert_eq!(mk("Ultrawide 3440 x 1440").resolution_badge(), Some("UW"));
        assert_eq!(mk("Dual 3840 x 1080").resolution_badge(), Some("Dual"));
        assert_eq!(mk("Other").resolution_badge(), None);
    }
}
