use std::collections::{HashSet, VecDeque};
use std::ptr::{null, null_mut};

use windows_sys::Win32::Foundation::{COLORREF, HWND, POINT, RECT};
use windows_sys::Win32::Graphics::Gdi::{
    ClientToScreen, IntersectClipRect, SelectClipRgn, DT_CENTER, DT_END_ELLIPSIS, DT_LEFT,
    DT_NOPREFIX, DT_RIGHT, DT_SINGLELINE, DT_VCENTER, DT_WORDBREAK, HDC,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, DestroyMenu, MoveWindow, PostMessageW, ShowWindow,
    TrackPopupMenuEx, MF_CHECKED, MF_STRING, MF_UNCHECKED, SW_HIDE, SW_SHOW, TPM_LEFTALIGN,
    TPM_NONOTIFY, TPM_RETURNCMD, TPM_TOPALIGN, WM_APP,
};

use crate::image_util::{decode_bytes_to_thumbnail, OwnedBitmap, ThumbnailCache};
use crate::parser::{format_bytes, format_compact_count};
use crate::steam_api::download_bytes;
use crate::theme::{
    argb, draw_placeholder_thumb, draw_text, measure_text_width, point_in_rect, scale, to_wide,
    FontSet, GpCanvas, COL_ACCENT_ARGB, COL_ACCENT_HOVER_ARGB, COL_ACCENT_PRESSED_ARGB,
    COL_ACCENT_SOFT_ARGB, COL_ACCENT_TEXT, COL_BORDER_ARGB, COL_BORDER_FOCUS_ARGB,
    COL_BORDER_SUBTLE_ARGB, COL_DANGER_ARGB, COL_DANGER_HOVER_ARGB, COL_INPUT_BG_ARGB, COL_SUCCESS,
    COL_SUCCESS_ARGB, COL_SUCCESS_BG_ARGB, COL_SURFACE_ALT_ARGB, COL_SURFACE_ARGB,
    COL_SURFACE_HOVER_ARGB, COL_TEXT_MUTED, COL_TEXT_PRIMARY, COL_TEXT_SECONDARY, COL_TEXT_WHITE,
    COL_THUMB_BG_ARGB, COL_WARNING, COL_WARNING_BG_ARGB,
};
use crate::workshop_browse::{
    fetch_workshop_browse, BrowseCategory, BrowseDays, BrowseItem, BrowsePage, BrowseQuery,
    BrowseRating, BrowseResolution, BrowseSort, BrowseType,
};

pub const WM_APP_BROWSE_DONE: u32 = WM_APP + 20;
pub const WM_APP_BROWSE_THUMB: u32 = WM_APP + 21;

const MAX_CONCURRENT_THUMB_WORKERS: usize = 2;
const MAX_BROWSE_THUMB_CACHE: usize = 18;

pub struct BrowseDoneMsg {
    pub seq: u64,
    pub result: Result<BrowsePage, String>,
}

pub struct BrowseThumbMsg {
    pub seq: u64,
    pub item_id: String,
    pub bitmap: Option<OwnedBitmap>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum BrowseHit {
    None,
    SearchBtn,
    ResetBtn,
    SortBtn,
    DaysBtn,
    TypeBtn,
    ResBtn,
    CategoryBtn,
    RatingBtn,
    Rank,
    PrevPageBtn,
    NextPageBtn,
    CancelDownloadBtn,
    CardDownload(usize),
    CardDetails(usize),
}

pub enum BrowseAction {
    None,
    Redraw,
    StartDownload(BrowseItem),
    OpenDetails(BrowseItem),
    CancelDownload,
}

pub struct BrowseLayout {
    pub filter_card: RECT,
    pub search_box: RECT,
    pub search_btn: RECT,
    rank_btn: RECT,
    pub reset_btn: RECT,
    pub sort_btn: RECT,
    pub days_btn: RECT,
    pub type_btn: RECT,
    pub res_btn: RECT,
    pub cat_btn: RECT,
    pub rating_btn: RECT,
    pub total_label: RECT,
    pub grid_card: RECT,
    pub grid_viewport: RECT,
    pub scrollbar_track: RECT,
    pub footer_bar: RECT,
    pub status_progress: RECT,
    pub status_text: RECT,
    pub cancel_btn: RECT,
    pub prev_btn: RECT,
    pub page_label: RECT,
    pub next_btn: RECT,
    pub cols: i32,
    pub card_w: i32,
    pub card_h: i32,
    pub thumb_h: i32,
    pub gap: i32,
}

impl Default for BrowseLayout {
    fn default() -> Self {
        unsafe { std::mem::zeroed() }
    }
}

const ORDER: [&str; 6] = [
    "Steam order",
    "Most subscribers",
    "Most views",
    "Most favorites",
    "Most votes",
    "Smallest file",
];
fn ranked(page: &BrowsePage, rank: usize) -> BrowsePage {
    let mut sorted = page.clone();
    match rank {
        1 => sorted
            .items
            .sort_by_key(|v| std::cmp::Reverse(v.subscriptions)),
        2 => sorted.items.sort_by_key(|v| std::cmp::Reverse(v.views)),
        3 => sorted.items.sort_by_key(|v| std::cmp::Reverse(v.favorited)),
        4 => sorted.items.sort_by_key(|v| std::cmp::Reverse(v.votes)),
        5 => sorted.items.sort_by_key(|v| v.file_size),
        _ => (),
    }
    sorted
}
pub struct BrowseState {
    rank: usize,
    original: Option<BrowsePage>,
    pub search_edit: HWND,
    pub query: BrowseQuery,
    pub page_data: Option<BrowsePage>,
    pub loading: bool,
    pub loaded_once: bool,
    pub error: Option<String>,
    pub seq: u64,
    pub scroll_y: i32,
    pub layout: BrowseLayout,
    pub hovered: BrowseHit,
    pub pressed: BrowseHit,
    thumb_cache: ThumbnailCache,
    inflight_thumbs: HashSet<String>,
    pending_thumbs: VecDeque<(u64, String, String, String, i32, i32)>,
    active_thumb_workers: usize,
}

impl BrowseState {
    pub fn new(search_edit: HWND) -> Self {
        Self {
            search_edit,
            rank: 0,
            original: None,
            query: BrowseQuery::default(),
            page_data: None,
            loading: false,
            loaded_once: false,
            error: None,
            seq: 0,
            scroll_y: 0,
            layout: BrowseLayout::default(),
            hovered: BrowseHit::None,
            pressed: BrowseHit::None,
            thumb_cache: ThumbnailCache::new(MAX_BROWSE_THUMB_CACHE),
            inflight_thumbs: HashSet::new(),
            pending_thumbs: VecDeque::new(),
            active_thumb_workers: 0,
        }
    }

    pub fn set_visible(&self, visible: bool) {
        unsafe {
            ShowWindow(self.search_edit, if visible { SW_SHOW } else { SW_HIDE });
        }
    }

    pub fn reset_thumbs(&mut self) {
        self.thumb_cache.clear();
        self.inflight_thumbs.clear();
        self.pending_thumbs.clear();
    }

    pub fn start_fetch(
        &mut self,
        hwnd: HWND,
        app_id: String,
        search_text: String,
        reset_page: bool,
    ) {
        if reset_page {
            self.query.page = 1;
        }
        self.query.search_text = search_text.trim().to_string();
        self.seq = self.seq.wrapping_add(1);
        let seq = self.seq;
        self.loading = true;
        self.loaded_once = true;
        self.error = None;
        self.scroll_y = 0;
        self.reset_thumbs();

        let query = self.query.clone();
        let hwnd_raw = hwnd as usize;
        std::thread::spawn(move || {
            let result = fetch_workshop_browse(&app_id, &query);
            let ptr = Box::into_raw(Box::new(BrowseDoneMsg { seq, result }));
            let ok = unsafe { PostMessageW(hwnd_raw as HWND, WM_APP_BROWSE_DONE, 0, ptr as isize) };
            if ok == 0 {
                unsafe { drop(Box::from_raw(ptr)) };
            }
        });
    }

    pub fn on_browse_done(&mut self, msg: BrowseDoneMsg) -> bool {
        if msg.seq != self.seq {
            return false;
        }
        self.loading = false;
        match msg.result {
            Ok(page) => {
                self.error = None;
                self.query.page = page.current_page;
                self.page_data = Some(ranked(&page, self.rank));
                self.original = Some(page);
            }
            Err(err) => {
                self.error = Some(err);
                self.page_data = None;
                self.original = None;
            }
        }
        true
    }

    pub fn on_thumb_done(&mut self, hwnd: HWND, msg: BrowseThumbMsg) -> bool {
        self.active_thumb_workers = self.active_thumb_workers.saturating_sub(1);
        let changed = if msg.seq == self.seq {
            self.inflight_thumbs.remove(&msg.item_id);
            if let Some(bmp) = msg.bitmap {
                self.thumb_cache.insert(msg.item_id, bmp);
                true
            } else {
                false
            }
        } else {
            false
        };
        self.pump_thumb_workers(hwnd);
        changed
    }

    fn queue_thumb(&mut self, hwnd: HWND, item: &BrowseItem, tw: i32, th: i32) {
        if item.preview_url.is_empty()
            || self.thumb_cache.get(&item.item_id).is_some()
            || self.inflight_thumbs.contains(&item.item_id)
        {
            return;
        }
        if self
            .pending_thumbs
            .iter()
            .any(|(_, id, _, _, _, _)| id == &item.item_id)
        {
            return;
        }
        self.pending_thumbs.push_back((
            self.seq,
            item.item_id.clone(),
            item.thumbnail_url(),
            item.preview_url.clone(),
            tw,
            th,
        ));
        self.pump_thumb_workers(hwnd);
    }

    fn pump_thumb_workers(&mut self, hwnd: HWND) {
        while self.active_thumb_workers < MAX_CONCURRENT_THUMB_WORKERS {
            let Some((seq, item_id, thumb_url, raw_url, tw, th)) = self.pending_thumbs.pop_front()
            else {
                break;
            };
            if seq != self.seq {
                continue;
            }
            if self.thumb_cache.get(&item_id).is_some() || self.inflight_thumbs.contains(&item_id) {
                continue;
            }
            self.inflight_thumbs.insert(item_id.clone());
            self.active_thumb_workers += 1;
            let hwnd_raw = hwnd as usize;
            std::thread::spawn(move || {
                let bytes = download_bytes(&thumb_url, 6 * 1024 * 1024)
                    .or_else(|_| download_bytes(&raw_url, 8 * 1024 * 1024))
                    .ok();
                let bitmap = bytes.and_then(|b| {
                    decode_bytes_to_thumbnail(&b, tw.max(80), th.max(45), COL_THUMB_BG_ARGB)
                });
                let ptr = Box::into_raw(Box::new(BrowseThumbMsg {
                    seq,
                    item_id,
                    bitmap,
                }));
                let ok =
                    unsafe { PostMessageW(hwnd_raw as HWND, WM_APP_BROWSE_THUMB, 0, ptr as isize) };
                if ok == 0 {
                    unsafe { drop(Box::from_raw(ptr)) };
                }
            });
        }
    }

    pub fn recompute_layout(
        &mut self,
        client_w: i32,
        client_h: i32,
        header_h: i32,
        dpi: u32,
        visible: bool,
    ) {
        let pad = scale(18, dpi);
        let card_pad = scale(12, dpi);
        let inner_w = (client_w - pad * 2).max(200);
        let mut l = BrowseLayout::default();

        // Filter card at top
        let input_h = scale(34, dpi);
        let row1_y = header_h + scale(10, dpi) + card_pad;
        let row2_y = row1_y + input_h + scale(10, dpi);
        let pill_h = scale(28, dpi);
        let filter_bottom = row2_y + pill_h + card_pad;

        l.filter_card = RECT {
            left: pad,
            top: header_h + scale(10, dpi),
            right: pad + inner_w,
            bottom: filter_bottom,
        };

        let gap = scale(8, dpi);
        let reset_w = scale(68, dpi);
        let search_w = scale(80, dpi);
        l.reset_btn = RECT {
            left: l.filter_card.right - card_pad - reset_w,
            top: row1_y,
            right: l.filter_card.right - card_pad,
            bottom: row1_y + input_h,
        };
        l.search_btn = RECT {
            left: l.reset_btn.left - gap - search_w,
            top: row1_y,
            right: l.reset_btn.left - gap,
            bottom: row1_y + input_h,
        };
        l.rank_btn = RECT {
            left: l.search_btn.left - gap - scale(173, dpi),
            right: l.search_btn.left - gap,
            top: row1_y,
            bottom: row1_y + input_h,
        };
        l.search_box = RECT {
            left: l.filter_card.left + card_pad,
            top: row1_y,
            right: l.rank_btn.left - gap,
            bottom: row1_y + input_h,
        };

        // Filter pills row
        let mut fx = l.filter_card.left + card_pad;
        let mk_pill = |fx: &mut i32, w: i32| -> RECT {
            let w = if client_w < scale(790, dpi) {
                w.min(90)
            } else {
                w
            };
            let r = RECT {
                left: *fx,
                top: row2_y,
                right: *fx + scale(w, dpi),
                bottom: row2_y + pill_h,
            };
            *fx = r.right + scale(7, dpi);
            r
        };
        l.sort_btn = mk_pill(
            &mut fx,
            if client_w >= scale(950, dpi) {
                128
            } else {
                102
            },
        );
        l.days_btn = mk_pill(&mut fx, 100);
        l.type_btn = mk_pill(&mut fx, 94);
        l.res_btn = mk_pill(&mut fx, 100);
        l.cat_btn = mk_pill(
            &mut fx,
            if client_w >= scale(950, dpi) {
                128
            } else {
                102
            },
        );
        l.rating_btn = mk_pill(&mut fx, 98);
        l.total_label = RECT {
            left: fx + scale(6, dpi),
            top: row2_y,
            right: l.filter_card.right - card_pad,
            bottom: row2_y + pill_h,
        };

        // Footer bar
        let footer_h = scale(42, dpi);
        l.footer_bar = RECT {
            left: pad,
            top: client_h - pad - footer_h,
            right: pad + inner_w,
            bottom: client_h - pad,
        };
        let pg_h = scale(28, dpi);
        let pg_y = l.footer_bar.top + (footer_h - pg_h) / 2;
        l.next_btn = RECT {
            left: l.footer_bar.right - scale(10, dpi) - scale(76, dpi),
            top: pg_y,
            right: l.footer_bar.right - scale(10, dpi),
            bottom: pg_y + pg_h,
        };
        l.page_label = RECT {
            left: l.next_btn.left - scale(108, dpi),
            top: pg_y,
            right: l.next_btn.left - scale(6, dpi),
            bottom: pg_y + pg_h,
        };
        l.prev_btn = RECT {
            left: l.page_label.left - scale(6, dpi) - scale(76, dpi),
            top: pg_y,
            right: l.page_label.left - scale(6, dpi),
            bottom: pg_y + pg_h,
        };
        l.cancel_btn = RECT {
            left: l.prev_btn.left - scale(14, dpi) - scale(68, dpi),
            top: pg_y,
            right: l.prev_btn.left - scale(14, dpi),
            bottom: pg_y + pg_h,
        };
        l.status_progress = RECT {
            left: l.footer_bar.left + scale(12, dpi),
            top: l.footer_bar.top + scale(8, dpi),
            right: (l.cancel_btn.left - scale(12, dpi)).max(l.footer_bar.left + scale(80, dpi)),
            bottom: l.footer_bar.top + scale(15, dpi),
        };
        l.status_text = RECT {
            left: l.footer_bar.left + scale(12, dpi),
            top: l.footer_bar.top + scale(18, dpi),
            right: (l.prev_btn.left - scale(12, dpi)).max(l.footer_bar.left + scale(80, dpi)),
            bottom: l.footer_bar.bottom - scale(4, dpi),
        };

        // Main card grid container
        let grid_top = l.filter_card.bottom + scale(10, dpi);
        let grid_bottom = (l.footer_bar.top - scale(10, dpi)).max(grid_top + scale(100, dpi));
        l.grid_card = RECT {
            left: pad,
            top: grid_top,
            right: pad + inner_w,
            bottom: grid_bottom,
        };
        l.grid_viewport = RECT {
            left: l.grid_card.left + scale(10, dpi),
            top: l.grid_card.top + scale(10, dpi),
            right: l.grid_card.right - scale(16, dpi),
            bottom: l.grid_card.bottom - scale(10, dpi),
        };
        l.scrollbar_track = RECT {
            left: l.grid_card.right - scale(10, dpi),
            top: l.grid_viewport.top,
            right: l.grid_card.right - scale(4, dpi),
            bottom: l.grid_viewport.bottom,
        };

        let vp_w = (l.grid_viewport.right - l.grid_viewport.left).max(200);
        let grid_gap = scale(12, dpi);
        let cols = if client_w >= scale(1200, dpi) {
            4
        } else if client_w >= scale(925, dpi) {
            3
        } else {
            2
        };
        let card_w = ((vp_w - grid_gap * (cols - 1) - scale(4, dpi)) / cols).max(scale(180, dpi));
        let thumb_h = (card_w * 9) / 16;
        let info_h = scale(137, dpi);
        l.cols = cols;
        l.gap = grid_gap;
        l.card_w = card_w;
        l.thumb_h = thumb_h;
        l.card_h = thumb_h + info_h;

        // Position search EDIT inside rounded box
        if visible {
            let ex_pad = scale(10, dpi);
            let edit_h = scale(20, dpi);
            let ey = l.search_box.top + (input_h - edit_h) / 2 + scale(1, dpi);
            unsafe {
                MoveWindow(
                    self.search_edit,
                    l.search_box.left + ex_pad + scale(22, dpi),
                    ey,
                    (l.search_box.right - l.search_box.left - ex_pad * 2 - scale(22, dpi)).max(20),
                    edit_h,
                    1,
                );
                ShowWindow(self.search_edit, SW_SHOW);
            }
        } else {
            unsafe {
                ShowWindow(self.search_edit, SW_HIDE);
            }
        }

        self.layout = l;
        let max_s = self.max_scroll_y();
        if self.scroll_y > max_s {
            self.scroll_y = max_s;
        }
    }

    pub fn max_scroll_y(&self) -> i32 {
        let count = self
            .page_data
            .as_ref()
            .map(|p| p.items.len() as i32)
            .unwrap_or(0);
        if count == 0 || self.layout.cols <= 0 {
            return 0;
        }
        let rows = (count + self.layout.cols - 1) / self.layout.cols;
        let total_h = rows * self.layout.card_h + (rows - 1).max(0) * self.layout.gap;
        let view_h = (self.layout.grid_viewport.bottom - self.layout.grid_viewport.top).max(0);
        (total_h - view_h).max(0)
    }

    pub fn scroll_by(&mut self, delta: i32) -> bool {
        let max_s = self.max_scroll_y();
        let next = (self.scroll_y + delta).clamp(0, max_s);
        if next != self.scroll_y {
            self.scroll_y = next;
            true
        } else {
            false
        }
    }

    fn card_rects(&self, idx: usize, dpi: u32) -> (RECT, RECT, RECT, RECT) {
        let l = &self.layout;
        let col = (idx as i32) % l.cols.max(1);
        let row = (idx as i32) / l.cols.max(1);
        let left = l.grid_viewport.left + scale(2, dpi) + col * (l.card_w + l.gap);
        let top = l.grid_viewport.top + scale(2, dpi) + row * (l.card_h + l.gap) - self.scroll_y;
        let card = RECT {
            left,
            top,
            right: left + l.card_w,
            bottom: top + l.card_h,
        };
        let thumb = RECT {
            left: card.left + 1,
            top: card.top + 1,
            right: card.right - 1,
            bottom: card.top + l.thumb_h,
        };
        let btn_h = scale(26, dpi);
        let btn_y = card.bottom - scale(8, dpi) - btn_h;
        let pad = scale(8, dpi);
        let detail_w = scale(72, dpi);
        let details_btn = RECT {
            left: card.right - pad - detail_w,
            top: btn_y,
            right: card.right - pad,
            bottom: btn_y + btn_h,
        };
        let dl_btn = RECT {
            left: card.left + pad,
            top: btn_y,
            right: details_btn.left - scale(6, dpi),
            bottom: btn_y + btn_h,
        };
        (card, thumb, dl_btn, details_btn)
    }

    pub fn hit_test(&self, x: i32, y: i32, dpi: u32, is_busy: bool) -> BrowseHit {
        let l = &self.layout;
        if point_in_rect(x, y, l.rank_btn) {
            return BrowseHit::Rank;
        }
        if point_in_rect(x, y, l.search_btn) {
            return BrowseHit::SearchBtn;
        }
        if point_in_rect(x, y, l.reset_btn) {
            return BrowseHit::ResetBtn;
        }
        if point_in_rect(x, y, l.sort_btn) {
            return BrowseHit::SortBtn;
        }
        if point_in_rect(x, y, l.days_btn)
            && matches!(self.query.sort, BrowseSort::Trend | BrowseSort::TopRated)
        {
            return BrowseHit::DaysBtn;
        }
        if point_in_rect(x, y, l.type_btn) {
            return BrowseHit::TypeBtn;
        }
        if point_in_rect(x, y, l.res_btn) {
            return BrowseHit::ResBtn;
        }
        if point_in_rect(x, y, l.cat_btn) {
            return BrowseHit::CategoryBtn;
        }
        if point_in_rect(x, y, l.rating_btn) {
            return BrowseHit::RatingBtn;
        }
        if point_in_rect(x, y, l.prev_btn) {
            return BrowseHit::PrevPageBtn;
        }
        if point_in_rect(x, y, l.next_btn) {
            return BrowseHit::NextPageBtn;
        }
        if is_busy && point_in_rect(x, y, l.cancel_btn) {
            return BrowseHit::CancelDownloadBtn;
        }
        if point_in_rect(x, y, l.grid_viewport) {
            if let Some(ref page) = self.page_data {
                for idx in 0..page.items.len() {
                    let (card, _, dl_btn, details_btn) = self.card_rects(idx, dpi);
                    if card.bottom < l.grid_viewport.top || card.top > l.grid_viewport.bottom {
                        continue;
                    }
                    if point_in_rect(x, y, dl_btn) {
                        return BrowseHit::CardDownload(idx);
                    }
                    if point_in_rect(x, y, details_btn) || point_in_rect(x, y, card) {
                        return BrowseHit::CardDetails(idx);
                    }
                }
            }
        }
        BrowseHit::None
    }

    pub fn handle_click(
        &mut self,
        hwnd: HWND,
        hit: BrowseHit,
        app_id: &str,
        search_text: &str,
    ) -> BrowseAction {
        match hit {
            BrowseHit::None => BrowseAction::None,
            BrowseHit::SearchBtn => {
                self.start_fetch(hwnd, app_id.to_string(), search_text.to_string(), true);
                BrowseAction::Redraw
            }
            BrowseHit::Rank => {
                let choices = ORDER
                    .iter()
                    .enumerate()
                    .map(|(i, t)| (*t, i == self.rank))
                    .collect::<Vec<_>>();
                if let Some(i) = show_popup_menu(hwnd, self.layout.rank_btn, &choices) {
                    self.rank = i;
                    self.scroll_y = 0;
                    self.page_data = self.original.as_ref().map(|p| ranked(p, i));
                }
                BrowseAction::Redraw
            }
            BrowseHit::ResetBtn => {
                self.rank = 0;
                self.query = BrowseQuery::default();
                unsafe {
                    windows_sys::Win32::UI::WindowsAndMessaging::SetWindowTextW(
                        self.search_edit,
                        to_wide("").as_ptr(),
                    );
                }
                self.start_fetch(hwnd, app_id.to_string(), String::new(), true);
                BrowseAction::Redraw
            }
            BrowseHit::SortBtn => {
                let items: Vec<(&str, bool)> = BrowseSort::ALL
                    .iter()
                    .map(|s| (s.label(), *s == self.query.sort))
                    .collect();
                if let Some(i) = show_popup_menu(hwnd, self.layout.sort_btn, &items) {
                    self.query.sort = BrowseSort::ALL[i];
                    self.start_fetch(hwnd, app_id.to_string(), search_text.to_string(), true);
                    return BrowseAction::Redraw;
                }
                BrowseAction::None
            }
            BrowseHit::DaysBtn => {
                let items: Vec<(&str, bool)> = BrowseDays::ALL
                    .iter()
                    .map(|d| (d.label(), *d == self.query.days))
                    .collect();
                if let Some(i) = show_popup_menu(hwnd, self.layout.days_btn, &items) {
                    self.query.days = BrowseDays::ALL[i];
                    self.start_fetch(hwnd, app_id.to_string(), search_text.to_string(), true);
                    return BrowseAction::Redraw;
                }
                BrowseAction::None
            }
            BrowseHit::TypeBtn => {
                let items: Vec<(&str, bool)> = BrowseType::ALL
                    .iter()
                    .map(|t| (t.label(), *t == self.query.item_type))
                    .collect();
                if let Some(i) = show_popup_menu(hwnd, self.layout.type_btn, &items) {
                    self.query.item_type = BrowseType::ALL[i];
                    self.start_fetch(hwnd, app_id.to_string(), search_text.to_string(), true);
                    return BrowseAction::Redraw;
                }
                BrowseAction::None
            }
            BrowseHit::ResBtn => {
                let items: Vec<(&str, bool)> = BrowseResolution::ALL
                    .iter()
                    .map(|r| (r.label(), *r == self.query.resolution))
                    .collect();
                if let Some(i) = show_popup_menu(hwnd, self.layout.res_btn, &items) {
                    self.query.resolution = BrowseResolution::ALL[i];
                    self.start_fetch(hwnd, app_id.to_string(), search_text.to_string(), true);
                    return BrowseAction::Redraw;
                }
                BrowseAction::None
            }
            BrowseHit::CategoryBtn => {
                let items: Vec<(&str, bool)> = BrowseCategory::ALL
                    .iter()
                    .map(|c| (c.label(), *c == self.query.category))
                    .collect();
                if let Some(i) = show_popup_menu(hwnd, self.layout.cat_btn, &items) {
                    self.query.category = BrowseCategory::ALL[i];
                    self.start_fetch(hwnd, app_id.to_string(), search_text.to_string(), true);
                    return BrowseAction::Redraw;
                }
                BrowseAction::None
            }
            BrowseHit::RatingBtn => {
                let items: Vec<(&str, bool)> = BrowseRating::ALL
                    .iter()
                    .map(|r| (r.label(), *r == self.query.rating))
                    .collect();
                if let Some(i) = show_popup_menu(hwnd, self.layout.rating_btn, &items) {
                    self.query.rating = BrowseRating::ALL[i];
                    self.start_fetch(hwnd, app_id.to_string(), search_text.to_string(), true);
                    return BrowseAction::Redraw;
                }
                BrowseAction::None
            }
            BrowseHit::PrevPageBtn => {
                if self.query.page > 1 && !self.loading {
                    self.query.page -= 1;
                    self.start_fetch(hwnd, app_id.to_string(), search_text.to_string(), false);
                    return BrowseAction::Redraw;
                }
                BrowseAction::None
            }
            BrowseHit::NextPageBtn => {
                let total_pages = self.page_data.as_ref().map(|p| p.total_pages).unwrap_or(1);
                if self.query.page < total_pages && !self.loading {
                    self.query.page += 1;
                    self.start_fetch(hwnd, app_id.to_string(), search_text.to_string(), false);
                    return BrowseAction::Redraw;
                }
                BrowseAction::None
            }
            BrowseHit::CancelDownloadBtn => BrowseAction::CancelDownload,
            BrowseHit::CardDownload(idx) => {
                if let Some(item) = self
                    .page_data
                    .as_ref()
                    .and_then(|p| p.items.get(idx))
                    .cloned()
                {
                    BrowseAction::StartDownload(item)
                } else {
                    BrowseAction::None
                }
            }
            BrowseHit::CardDetails(idx) => {
                if let Some(item) = self
                    .page_data
                    .as_ref()
                    .and_then(|p| p.items.get(idx))
                    .cloned()
                {
                    BrowseAction::OpenDetails(item)
                } else {
                    BrowseAction::None
                }
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn paint(
        &mut self,
        hwnd: HWND,
        hdc: HDC,
        canvas: &GpCanvas,
        fonts: &FontSet,
        dpi: u32,
        saved_ids: &HashSet<String>,
        active_download_id: Option<&str>,
        is_busy: bool,
        progress_fraction: f32,
        progress_indeterminate: bool,
        progress_phase: f32,
        status_text: &str,
        status_color: COLORREF,
    ) {
        // Snapshot layout rects before mutating thumbnail queue
        let filter_card = self.layout.filter_card;
        let search_box = self.layout.search_box;
        let search_btn = self.layout.search_btn;
        let reset_btn = self.layout.reset_btn;
        let sort_btn = self.layout.sort_btn;
        let days_btn = self.layout.days_btn;
        let type_btn = self.layout.type_btn;
        let res_btn = self.layout.res_btn;
        let cat_btn = self.layout.cat_btn;
        let rating_btn = self.layout.rating_btn;
        let total_label = self.layout.total_label;
        let grid_card = self.layout.grid_card;
        let grid_viewport = self.layout.grid_viewport;
        let scrollbar_track = self.layout.scrollbar_track;
        let footer_bar = self.layout.footer_bar;
        let status_progress = self.layout.status_progress;
        let status_rect = self.layout.status_text;
        let cancel_btn = self.layout.cancel_btn;
        let prev_btn = self.layout.prev_btn;
        let page_label = self.layout.page_label;
        let next_btn = self.layout.next_btn;
        let card_w = self.layout.card_w;
        let thumb_h = self.layout.thumb_h;

        // Filter card
        canvas.fill_stroke_round_rect(
            filter_card,
            scale(10, dpi) as f32,
            COL_SURFACE_ARGB,
            COL_BORDER_ARGB,
            1.0,
        );
        canvas.fill_stroke_round_rect(
            search_box,
            scale(7, dpi) as f32,
            COL_INPUT_BG_ARGB,
            COL_BORDER_ARGB,
            1.0,
        );
        draw_primary_btn(
            hdc,
            canvas,
            fonts,
            search_btn,
            "Search",
            self.hovered == BrowseHit::SearchBtn,
            self.pressed == BrowseHit::SearchBtn,
            dpi,
        );
        draw_sec_btn(
            hdc,
            canvas,
            fonts,
            reset_btn,
            "Reset",
            self.hovered == BrowseHit::ResetBtn,
            self.pressed == BrowseHit::ResetBtn,
            dpi,
        );

        draw_filter_pill(
            hdc,
            canvas,
            fonts,
            self.layout.rank_btn,
            &format!("Page: {} ▾", ORDER[self.rank]),
            self.hovered == BrowseHit::Rank,
            true,
            dpi,
        );
        let search_icon = RECT {
            left: search_box.left + scale(12, dpi),
            top: search_box.top + scale(9, dpi),
            right: search_box.left + scale(23, dpi),
            bottom: search_box.top + scale(20, dpi),
        };
        canvas.draw_round_rect(search_icon, 5.0, None, Some(COL_ACCENT_HOVER_ARGB), 2.0);
        for k in 0..5 {
            canvas.fill_circle(
                (search_icon.right + scale(k, dpi)) as f32,
                (search_icon.bottom + scale(k, dpi)) as f32,
                1.2,
                COL_ACCENT_HOVER_ARGB,
            );
        }
        let days_active = matches!(self.query.sort, BrowseSort::Trend | BrowseSort::TopRated);
        draw_filter_pill(
            hdc,
            canvas,
            fonts,
            sort_btn,
            &format!("{} ▾", self.query.sort.short_label()),
            self.hovered == BrowseHit::SortBtn,
            true,
            dpi,
        );
        draw_filter_pill(
            hdc,
            canvas,
            fonts,
            days_btn,
            &format!("{} ▾", self.query.days.label()),
            self.hovered == BrowseHit::DaysBtn,
            days_active,
            dpi,
        );
        draw_filter_pill(
            hdc,
            canvas,
            fonts,
            type_btn,
            &format!("{} ▾", self.query.item_type.label()),
            self.hovered == BrowseHit::TypeBtn,
            true,
            dpi,
        );
        draw_filter_pill(
            hdc,
            canvas,
            fonts,
            res_btn,
            &format!("{} ▾", self.query.resolution.label()),
            self.hovered == BrowseHit::ResBtn,
            true,
            dpi,
        );
        draw_filter_pill(
            hdc,
            canvas,
            fonts,
            cat_btn,
            &format!("{} ▾", self.query.category.short_label()),
            self.hovered == BrowseHit::CategoryBtn,
            true,
            dpi,
        );
        draw_filter_pill(
            hdc,
            canvas,
            fonts,
            rating_btn,
            &format!("{} ▾", self.query.rating.label()),
            self.hovered == BrowseHit::RatingBtn,
            true,
            dpi,
        );

        if let Some(ref page) = self
            .page_data
            .as_ref()
            .filter(|_| total_label.right - total_label.left > scale(70, dpi))
        {
            let txt = if self.layout.filter_card.right > scale(1100, dpi) {
                format!(
                    "{} results    •    Live on Steam",
                    format_compact_count(page.total_count)
                )
            } else {
                format!("{} results", format_compact_count(page.total_count))
            };
            draw_text(
                hdc,
                fonts.micro,
                &txt,
                total_label,
                COL_TEXT_MUTED,
                DT_RIGHT | DT_VCENTER | DT_SINGLELINE,
            );
        }

        // Grid card container
        canvas.fill_stroke_round_rect(
            grid_card,
            scale(10, dpi) as f32,
            COL_SURFACE_ARGB,
            COL_BORDER_ARGB,
            1.0,
        );

        if self.loading {
            draw_text(
                hdc,
                fonts.body,
                "Loading wallpapers from Steam Workshop…",
                grid_viewport,
                COL_TEXT_SECONDARY,
                DT_CENTER | DT_VCENTER | DT_SINGLELINE,
            );
        } else if let Some(ref err) = self.error {
            let msg =
                format!("Could not load Workshop.\n{err}\n\nClick Search or Reset to try again.");
            draw_text(
                hdc,
                fonts.body,
                &msg,
                grid_viewport,
                COL_WARNING,
                DT_CENTER | DT_VCENTER | DT_WORDBREAK,
            );
        } else if let Some(page) = self.page_data.clone() {
            if page.items.is_empty() {
                draw_text(
                    hdc,
                    fonts.body,
                    "No wallpapers matched your search or filters.",
                    grid_viewport,
                    COL_TEXT_MUTED,
                    DT_CENTER | DT_VCENTER | DT_SINGLELINE,
                );
            } else {
                unsafe {
                    IntersectClipRect(
                        hdc,
                        grid_viewport.left,
                        grid_viewport.top,
                        grid_viewport.right,
                        grid_viewport.bottom,
                    );
                }

                // Queue visible thumbnails first
                let mut visible_indices = Vec::new();
                for (idx, item) in page.items.iter().enumerate() {
                    let (card, _, _, _) = self.card_rects(idx, dpi);
                    if card.bottom < grid_viewport.top || card.top > grid_viewport.bottom {
                        continue;
                    }
                    visible_indices.push(idx);
                    self.queue_thumb(hwnd, item, card_w - 2, thumb_h - 1);
                }

                for idx in visible_indices {
                    let item = &page.items[idx];
                    let (card, thumb, dl_btn, details_btn) = self.card_rects(idx, dpi);
                    let hovered_card = matches!(
                        self.hovered,
                        BrowseHit::CardDownload(i) | BrowseHit::CardDetails(i) if i == idx
                    );
                    let is_saved = saved_ids.contains(&item.item_id);
                    let is_this_downloading = active_download_id == Some(item.item_id.as_str());

                    canvas.fill_stroke_round_rect(
                        card,
                        scale(9, dpi) as f32,
                        if hovered_card {
                            COL_SURFACE_HOVER_ARGB
                        } else {
                            COL_SURFACE_ALT_ARGB
                        },
                        if is_this_downloading {
                            COL_BORDER_FOCUS_ARGB
                        } else {
                            COL_BORDER_SUBTLE_ARGB
                        },
                        1.0,
                    );

                    // Thumbnail
                    if let Some(hbmp) = self.thumb_cache.get(&item.item_id) {
                        canvas.draw_bitmap_rounded(hbmp, thumb, scale(8, dpi) as f32);
                    } else {
                        draw_placeholder_thumb(hdc, canvas, thumb, dpi, "Loading…", fonts.micro);
                    }

                    // Overlay type badge (top-left) & resolution badge (top-right)
                    let t_label = item.wallpaper_type();
                    let tw = measure_text_width(hdc, fonts.micro, t_label) + scale(10, dpi);
                    let tb = RECT {
                        left: thumb.left + scale(6, dpi),
                        top: thumb.top + scale(6, dpi),
                        right: thumb.left + scale(6, dpi) + tw,
                        bottom: thumb.top + scale(24, dpi),
                    };
                    canvas.fill_round_rect(tb, scale(4, dpi) as f32, argb(205, 13, 16, 22));
                    draw_text(
                        hdc,
                        fonts.micro,
                        t_label,
                        tb,
                        COL_TEXT_PRIMARY,
                        DT_CENTER | DT_VCENTER | DT_SINGLELINE,
                    );

                    if let Some(res) = item.resolution_badge() {
                        let rw = measure_text_width(hdc, fonts.micro, res) + scale(10, dpi);
                        let rb = RECT {
                            left: thumb.right - scale(6, dpi) - rw,
                            top: thumb.top + scale(6, dpi),
                            right: thumb.right - scale(6, dpi),
                            bottom: thumb.top + scale(24, dpi),
                        };
                        canvas.fill_round_rect(rb, scale(4, dpi) as f32, argb(215, 29, 78, 216));
                        draw_text(
                            hdc,
                            fonts.micro,
                            res,
                            rb,
                            COL_TEXT_WHITE,
                            DT_CENTER | DT_VCENTER | DT_SINGLELINE,
                        );
                    }

                    // Title (up to 2 lines)
                    let title_r = RECT {
                        left: card.left + scale(8, dpi),
                        top: thumb.bottom + scale(6, dpi),
                        right: card.right - scale(8, dpi),
                        bottom: thumb.bottom + scale(40, dpi),
                    };
                    draw_text(
                        hdc,
                        fonts.small_semi,
                        &item.title,
                        title_r,
                        COL_TEXT_PRIMARY,
                        DT_LEFT | DT_WORDBREAK | DT_END_ELLIPSIS | DT_NOPREFIX,
                    );

                    let line = |offset: i32, text: &str, color| {
                        let r = RECT {
                            left: card.left + scale(10, dpi),
                            top: dl_btn.top - scale(offset, dpi),
                            right: card.right - scale(8, dpi),
                            bottom: dl_btn.top - scale(offset - 18, dpi),
                        };
                        draw_text(
                            hdc,
                            fonts.small,
                            text,
                            r,
                            color,
                            DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX,
                        );
                    };
                    let now = std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .unwrap_or_default()
                        .as_secs();
                    let age = age_label(now, item.updated);
                    line(61, &format!("{}{}", item.author, age), COL_TEXT_SECONDARY);
                    let rating = rating_label(item.star_rating, item.votes);
                    line(
                        41,
                        &format!("{rating}   ·   {}", format_bytes(item.file_size)),
                        COL_ACCENT_TEXT,
                    );
                    line(
                        21,
                        &format!(
                            "{} subs   ·   {} views   ·   {} favs",
                            format_compact_count(item.subscriptions),
                            format_compact_count(item.views),
                            format_compact_count(item.favorited)
                        ),
                        COL_TEXT_SECONDARY,
                    );

                    // Action button
                    if is_this_downloading {
                        canvas.fill_round_rect(dl_btn, scale(6, dpi) as f32, COL_WARNING_BG_ARGB);
                        draw_text(
                            hdc,
                            fonts.small_semi,
                            "Downloading…",
                            dl_btn,
                            COL_WARNING,
                            DT_CENTER | DT_VCENTER | DT_SINGLELINE,
                        );
                    } else if is_saved {
                        let bg = if self.hovered == BrowseHit::CardDownload(idx) {
                            COL_SURFACE_HOVER_ARGB
                        } else {
                            COL_SUCCESS_BG_ARGB
                        };
                        canvas.fill_stroke_round_rect(
                            dl_btn,
                            scale(6, dpi) as f32,
                            bg,
                            COL_SUCCESS_ARGB,
                            1.0,
                        );
                        draw_text(
                            hdc,
                            fonts.small_semi,
                            if item.wallpaper_type() == "VIDEO" {
                                "Use wallpaper"
                            } else {
                                "Open folder"
                            },
                            dl_btn,
                            COL_SUCCESS,
                            DT_CENTER | DT_VCENTER | DT_SINGLELINE,
                        );
                    } else {
                        draw_primary_btn(
                            hdc,
                            canvas,
                            fonts,
                            dl_btn,
                            if item.wallpaper_type() == "VIDEO" {
                                "Download"
                            } else {
                                "Save files"
                            },
                            self.hovered == BrowseHit::CardDownload(idx),
                            self.pressed == BrowseHit::CardDownload(idx),
                            dpi,
                        );
                    }

                    draw_sec_btn(
                        hdc,
                        canvas,
                        fonts,
                        details_btn,
                        "Steam ↗",
                        self.hovered == BrowseHit::CardDetails(idx),
                        self.pressed == BrowseHit::CardDetails(idx),
                        dpi,
                    );
                }

                unsafe {
                    SelectClipRgn(hdc, null_mut());
                }

                // Scrollbar thumb
                let max_s = self.max_scroll_y();
                if max_s > 0 {
                    let th = scrollbar_track.bottom - scrollbar_track.top;
                    let total_h = th + max_s;
                    let bar_h = ((th as f32 * th as f32 / total_h as f32) as i32)
                        .max(scale(26, dpi))
                        .min(th);
                    let bar_y = scrollbar_track.top
                        + ((self.scroll_y as f32 / max_s as f32) * (th - bar_h) as f32) as i32;
                    canvas.fill_round_rect(
                        RECT {
                            left: scrollbar_track.left,
                            top: bar_y,
                            right: scrollbar_track.right,
                            bottom: bar_y + bar_h,
                        },
                        scale(3, dpi) as f32,
                        COL_BORDER_ARGB,
                    );
                }
            }
        }

        // Footer bar
        canvas.fill_stroke_round_rect(
            footer_bar,
            scale(9, dpi) as f32,
            COL_SURFACE_ARGB,
            COL_BORDER_ARGB,
            1.0,
        );

        // Live progress inside footer
        let pr = scale(3, dpi) as f32;
        canvas.fill_round_rect(status_progress, pr, COL_INPUT_BG_ARGB);
        if is_busy && progress_indeterminate {
            let track_w = (status_progress.right - status_progress.left).max(1);
            let seg_w = (track_w / 3).max(scale(36, dpi)).min(track_w);
            let p = if progress_phase < 0.5 {
                progress_phase * 2.0
            } else {
                (1.0 - progress_phase) * 2.0
            };
            let x0 = status_progress.left + ((track_w - seg_w) as f32 * p) as i32;
            canvas.fill_round_rect(
                RECT {
                    left: x0,
                    top: status_progress.top,
                    right: (x0 + seg_w).min(status_progress.right),
                    bottom: status_progress.bottom,
                },
                pr,
                COL_ACCENT_ARGB,
            );
        } else if progress_fraction > 0.01 {
            let w = ((status_progress.right - status_progress.left) as f32
                * progress_fraction.clamp(0.0, 1.0)) as i32;
            canvas.fill_round_rect(
                RECT {
                    left: status_progress.left,
                    top: status_progress.top,
                    right: (status_progress.left + w).min(status_progress.right),
                    bottom: status_progress.bottom,
                },
                pr,
                if status_color == COL_SUCCESS {
                    COL_SUCCESS_ARGB
                } else {
                    COL_ACCENT_ARGB
                },
            );
        }
        draw_text(
            hdc,
            fonts.small,
            status_text,
            status_rect,
            status_color,
            DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX,
        );

        if is_busy {
            canvas.fill_round_rect(
                cancel_btn,
                scale(6, dpi) as f32,
                if self.hovered == BrowseHit::CancelDownloadBtn {
                    COL_DANGER_HOVER_ARGB
                } else {
                    COL_DANGER_ARGB
                },
            );
            draw_text(
                hdc,
                fonts.small_semi,
                "Cancel",
                cancel_btn,
                COL_TEXT_WHITE,
                DT_CENTER | DT_VCENTER | DT_SINGLELINE,
            );
        }

        let (cur_p, tot_p) = self
            .page_data
            .as_ref()
            .map(|p| (p.current_page, p.total_pages))
            .unwrap_or((self.query.page, 1));
        draw_sec_btn(
            hdc,
            canvas,
            fonts,
            prev_btn,
            "‹ Prev",
            self.hovered == BrowseHit::PrevPageBtn && cur_p > 1,
            self.pressed == BrowseHit::PrevPageBtn,
            dpi,
        );
        draw_text(
            hdc,
            fonts.small_semi,
            &format!("Page {cur_p} / {tot_p}"),
            page_label,
            COL_TEXT_SECONDARY,
            DT_CENTER | DT_VCENTER | DT_SINGLELINE,
        );
        draw_sec_btn(
            hdc,
            canvas,
            fonts,
            next_btn,
            "Next ›",
            self.hovered == BrowseHit::NextPageBtn && cur_p < tot_p,
            self.pressed == BrowseHit::NextPageBtn,
            dpi,
        );
    }
}

fn draw_primary_btn(
    hdc: HDC,
    canvas: &GpCanvas,
    fonts: &FontSet,
    rect: RECT,
    label: &str,
    hovered: bool,
    pressed: bool,
    dpi: u32,
) {
    let bg = if pressed {
        COL_ACCENT_PRESSED_ARGB
    } else if hovered {
        COL_ACCENT_HOVER_ARGB
    } else {
        COL_ACCENT_ARGB
    };
    canvas.fill_round_rect(rect, scale(6, dpi) as f32, bg);
    draw_text(
        hdc,
        fonts.small_semi,
        label,
        rect,
        COL_TEXT_WHITE,
        DT_CENTER | DT_VCENTER | DT_SINGLELINE,
    );
}

fn draw_sec_btn(
    hdc: HDC,
    canvas: &GpCanvas,
    fonts: &FontSet,
    rect: RECT,
    label: &str,
    hovered: bool,
    pressed: bool,
    dpi: u32,
) {
    let bg = if pressed {
        COL_ACCENT_SOFT_ARGB
    } else if hovered {
        COL_SURFACE_HOVER_ARGB
    } else {
        COL_SURFACE_ALT_ARGB
    };
    canvas.fill_stroke_round_rect(
        rect,
        scale(6, dpi) as f32,
        bg,
        if hovered {
            COL_BORDER_FOCUS_ARGB
        } else {
            COL_BORDER_ARGB
        },
        1.0,
    );
    draw_text(
        hdc,
        fonts.small_semi,
        label,
        rect,
        COL_TEXT_PRIMARY,
        DT_CENTER | DT_VCENTER | DT_SINGLELINE,
    );
}

fn draw_filter_pill(
    hdc: HDC,
    canvas: &GpCanvas,
    fonts: &FontSet,
    rect: RECT,
    label: &str,
    hovered: bool,
    enabled: bool,
    dpi: u32,
) {
    let bg = if !enabled {
        COL_INPUT_BG_ARGB
    } else if hovered {
        COL_SURFACE_HOVER_ARGB
    } else {
        COL_SURFACE_ALT_ARGB
    };
    let border = if enabled && hovered {
        COL_BORDER_FOCUS_ARGB
    } else {
        COL_BORDER_ARGB
    };
    let fg = if !enabled {
        COL_TEXT_MUTED
    } else if hovered {
        COL_ACCENT_TEXT
    } else {
        COL_TEXT_PRIMARY
    };
    canvas.fill_stroke_round_rect(rect, scale(14, dpi) as f32, bg, border, 1.0);
    draw_text(
        hdc,
        fonts.small,
        label,
        rect,
        fg,
        DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
    );
}

fn show_popup_menu(hwnd: HWND, anchor: RECT, items: &[(&str, bool)]) -> Option<usize> {
    unsafe {
        let menu = CreatePopupMenu();
        if menu.is_null() {
            return None;
        }
        for (idx, (label, checked)) in items.iter().enumerate() {
            let flags = MF_STRING | if *checked { MF_CHECKED } else { MF_UNCHECKED };
            let wide = to_wide(label);
            AppendMenuW(menu, flags, idx + 1, wide.as_ptr());
        }
        let mut pt = POINT {
            x: anchor.left,
            y: anchor.bottom + 2,
        };
        ClientToScreen(hwnd, &mut pt);
        let cmd = TrackPopupMenuEx(
            menu,
            TPM_LEFTALIGN | TPM_TOPALIGN | TPM_RETURNCMD | TPM_NONOTIFY,
            pt.x,
            pt.y,
            hwnd,
            null(),
        );
        DestroyMenu(menu);
        if cmd > 0 {
            Some((cmd - 1) as usize)
        } else {
            None
        }
    }
}

fn age_label(now: u64, updated: u64) -> String {
    if updated == 0 {
        return String::new();
    }
    let days = now.saturating_sub(updated) / 86400;
    let ago = match days {
        0 => "today".to_string(),
        1 => "yesterday".to_string(),
        2..=59 => format!("{days}d ago"),
        60..=364 => format!("{}mo ago", days / 30),
        _ => format!("{}y ago", days / 365),
    };
    format!("   ·   Updated {ago}")
}
fn rating_label(stars: u32, votes: u64) -> String {
    let label = if votes == 1 { "vote" } else { "votes" };
    let total = format_compact_count(votes);
    if stars == 0 {
        if votes == 0 {
            "Not rated".into()
        } else {
            format!("Unrated   ·   {total} {label}")
        }
    } else {
        format!("★ {stars} / 5   ({total} {label})")
    }
}
#[cfg(test)]
mod card_tests {
    use super::*;
    #[test]
    fn rating_without_stars() {
        assert_eq!(rating_label(0, 0), "Not rated");
        assert_eq!(rating_label(0, 1), "Unrated   ·   1 vote");
        assert_eq!(rating_label(5, 19), "★ 5 / 5   (19 votes)");
    }
    #[test]
    fn ranks_without_changing_steam_order() {
        let data = serde_json::json!({"results":[{"publishedfileid":"101","views":3,"subscriptions":50,"file_size":10},{"publishedfileid":"102","views":15,"subscriptions":8,"file_size":4}],"current_page":1});
        let html = format!(r#"<script id="valve-ssr-data">{data}</script>"#);
        let page = crate::workshop_browse::parse_workshop_ssr_html(&html).unwrap();
        for (i, id) in [(2, "102"), (5, "102"), (1, "101"), (0, "101")] {
            assert_eq!(ranked(&page, i).items[0].item_id, id)
        }
    }
}
