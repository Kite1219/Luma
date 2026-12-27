use std::collections::{HashMap, HashSet, VecDeque};
use std::ptr::{null, null_mut};

use windows_sys::Win32::Foundation::{COLORREF, HWND, POINT, RECT};
use windows_sys::Win32::Graphics::Gdi::{
    ClientToScreen, IntersectClipRect, SelectClipRgn, DT_CENTER, DT_EDITCONTROL, DT_END_ELLIPSIS,
    DT_LEFT, DT_NOPREFIX, DT_RIGHT, DT_SINGLELINE, DT_TOP, DT_VCENTER, DT_WORDBREAK, HDC, HFONT,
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
    argb, draw_placeholder_thumb, draw_text, measure_text_width, point_in_rect, rgb, scale,
    to_wide, FontSet, GpCanvas, COL_ACCENT_ARGB, COL_ACCENT_HOVER_ARGB, COL_ACCENT_PRESSED_ARGB,
    COL_ACCENT_SOFT_ARGB, COL_ACCENT_TEXT, COL_BORDER_ARGB, COL_BORDER_FOCUS_ARGB,
    COL_BORDER_SUBTLE_ARGB, COL_DANGER_ARGB, COL_DANGER_HOVER_ARGB, COL_INPUT_BG_ARGB, COL_SUCCESS,
    COL_SUCCESS_ARGB, COL_SUCCESS_BG_ARGB, COL_SURFACE_ALT_ARGB, COL_SURFACE_HOVER_ARGB,
    COL_TEXT_MUTED, COL_TEXT_PRIMARY, COL_TEXT_SECONDARY, COL_TEXT_WHITE, COL_THUMB_BG_ARGB,
    COL_WARNING, COL_WARNING_ARGB, COL_WARNING_BG_ARGB,
};
use crate::workshop_browse::{
    fetch_workshop_browse, BrowseCategory, BrowseDays, BrowseItem, BrowsePage, BrowseQuery,
    BrowseRating, BrowseResolution, BrowseSort, BrowseType,
};

pub const WM_APP_BROWSE_DONE: u32 = WM_APP + 20;
pub const WM_APP_BROWSE_THUMB: u32 = WM_APP + 21;

const MAX_CONCURRENT_THUMB_WORKERS: usize = 2;
// Steam serves ~320 px previews. Size each page to fit the bitmap budget.
const BITMAP_BUDGET: usize = 7 * 1024 * 1024;
fn preview_size(count: usize) -> (i32, i32) {
    let pixels = BITMAP_BUDGET / 4 / count.max(1);
    let w = ((pixels as f64 * 16.0 / 9.0).sqrt() as i32).clamp(1, 320);
    (w, (w * 9 / 16).max(1))
}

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
    JumpPage,
    PrevPageBtn,
    NextPageBtn,
    CancelDownloadBtn,
    CardDownload(usize),
    CardSteam(usize),
    CardDetails(usize),
}

struct CardRects {
    card: RECT,
    thumb: RECT,
    dl_btn: RECT,
    steam_btn: RECT,
}

pub enum BrowseAction {
    None,
    Redraw,
    StartDownload(BrowseItem),
    OpenDetails(BrowseItem),
    Preview(BrowseItem),
    CancelDownload,
}

pub fn rail_width(w:i32,h:i32,dpi:u32)->i32 {
    if w < scale(920,dpi) || h < scale(510,dpi) {return 0;}
    scale(if w >= scale(1230,dpi) {196} else {164},dpi)
}

pub struct BrowseLayout {
    pub rail: i32,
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
    pub page_field: RECT,
    pub go_btn: RECT,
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
    pub page_edit: HWND,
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
    failed_thumbs: HashSet<String>,
    thumb_cache: ThumbnailCache,
    inflight_thumbs: HashSet<String>,
    pending_thumbs: VecDeque<(u64, String, String, String, i32, i32)>,
    active_thumb_workers: usize,
}

impl BrowseState {
    pub fn new(search_edit: HWND, page_edit: HWND) -> Self {
        Self {
            search_edit,
            page_edit,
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
            failed_thumbs: HashSet::new(),
            thumb_cache: ThumbnailCache::new(1),
            inflight_thumbs: HashSet::new(),
            pending_thumbs: VecDeque::new(),
            active_thumb_workers: 0,
        }
    }

    pub fn set_visible(&self, visible: bool) {
        unsafe {
            ShowWindow(self.page_edit, if visible { SW_SHOW } else { SW_HIDE });
            ShowWindow(self.search_edit, if visible { SW_SHOW } else { SW_HIDE });
        }
    }

    pub fn sync_page(&self) {
        unsafe {
            use windows_sys::Win32::UI::{Input::KeyboardAndMouse::EnableWindow,WindowsAndMessaging::SetWindowTextW};
            SetWindowTextW(self.page_edit,to_wide(&self.query.page.to_string()).as_ptr());
            EnableWindow(self.page_edit,(!self.loading && self.page_data.is_some()) as i32);
        }
    }

    pub fn target_page(&self, text:&str)->Option<u32> {
        let page=text.trim().parse::<u32>().ok()?;
        (!self.loading && (1..=self.page_data.as_ref()?.total_pages).contains(&page)).then_some(page)
    }

    pub fn reset_thumbs(&mut self) {
        self.failed_thumbs.clear();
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
        self.sync_page();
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
                self.thumb_cache = ThumbnailCache::new(page.items.len().max(1));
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
        self.sync_page();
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
                self.failed_thumbs.insert(msg.item_id);
                false
            }
        } else {
            false
        };
        self.pump_thumb_workers(hwnd);
        changed
    }

    fn needs_thumb(&self, item: &BrowseItem) -> bool {
        !item.preview_url.is_empty()
            && !self.failed_thumbs.contains(&item.item_id)
            && self.thumb_cache.get(&item.item_id).is_none()
            && !self.inflight_thumbs.contains(&item.item_id)
    }

    fn queue_thumb_urls(
        &mut self,
        item_id: String,
        thumb_url: String,
        raw_url: String,
        tw: i32,
        th: i32,
    ) {
        if self
            .pending_thumbs
            .iter()
            .any(|(_, id, _, _, _, _)| id == &item_id)
        {
            return;
        }
        self.pending_thumbs
            .push_back((self.seq, item_id, thumb_url, raw_url, tw, th));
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
                let bitmap =
                    bytes.and_then(|b| decode_bytes_to_thumbnail(&b, tw, th, COL_THUMB_BG_ARGB));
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
        let rail = rail_width(client_w,client_h,dpi);
        let pad = scale(24, dpi);
        let card_pad = 0;
        let inner_w = (client_w - rail - pad * 2).max(200);
        let mut l = BrowseLayout { rail, ..Default::default() };

        // Filter card at top
        let input_h = scale(40, dpi);
        let row1_y = (if rail > 0 { 0 } else { header_h }) + scale(18, dpi);
        let row2_y = row1_y + input_h + scale(10, dpi);
        let pill_h = scale(32, dpi);
        let filter_bottom = row2_y + pill_h + card_pad;

        l.filter_card = RECT {
            left: rail + pad,
            top: row1_y,
            right: rail + pad + inner_w,
            bottom: filter_bottom,
        };

        let gap = scale(8, dpi);
        let reset_w = scale(67, dpi);
        let search_w = scale(92, dpi);
        l.reset_btn = RECT {
            left: l.filter_card.right - card_pad - reset_w,
            top: row1_y,
            right: l.filter_card.right - card_pad,
            bottom: row1_y + input_h,
        };
        l.search_btn = RECT {
            left: l.filter_card.right - search_w,
            top: row1_y,
            right: l.filter_card.right,
            bottom: row1_y + input_h,
        };
        l.rank_btn = RECT {
            left: l.reset_btn.left - gap - scale(184, dpi),
            right: l.reset_btn.left - gap,
            top: row1_y,
            bottom: row1_y + input_h,
        };
        l.search_box = RECT {
            left: l.filter_card.left + card_pad,
            top: row1_y,
            right: l.search_btn.left - gap,
            bottom: row1_y + input_h,
        };

        // Filter pills row
        let wide = rail > 0 || client_w >= scale(1060, dpi);
        if wide {
            for button in [&mut l.rank_btn, &mut l.reset_btn] {
                button.top = row2_y;
                button.bottom = row2_y + pill_h;
            }
        } else {
            l.search_box.right = l.rank_btn.left - 2 * gap - search_w;
            l.search_btn.left = l.search_box.right + gap;
            l.search_btn.right = l.search_btn.left + search_w;
        }
        let mut fx = l.filter_card.left + card_pad;
        let mk_pill = |fx: &mut i32, w: i32| -> RECT {
            let w = if client_w < scale(790, dpi) {
                w.min(89)
            } else {
                w
            };
            let r = RECT {
                left: *fx,
                top: row2_y,
                right: *fx + scale(w, dpi),
                bottom: row2_y + pill_h,
            };
            *fx = r.right + scale(4, dpi);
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
        if rail > 0 {
            fx = l.days_btn.right + gap;
            let mut y = scale(210, dpi);
            for button in [&mut l.type_btn, &mut l.res_btn, &mut l.cat_btn, &mut l.rating_btn] {
                *button = RECT {left: scale(14,dpi), right:rail-scale(14,dpi), top:y, bottom:y+scale(35,dpi)};
                y += scale(44,dpi);
            }
        }
        l.total_label = RECT {
            left: fx + scale(6, dpi),
            top: row2_y,
            right: if wide {
                l.rank_btn.left - gap
            } else {
                l.filter_card.right
            },
            bottom: row2_y + pill_h,
        };

        // Footer bar
        let footer_h = scale(52, dpi);
        l.footer_bar = RECT {
            left: rail + pad,
            top: client_h - footer_h,
            right: rail + pad + inner_w,
            bottom: client_h,
        };
        let pg_h = scale(28, dpi);
        let pg_y = l.footer_bar.top + (footer_h - pg_h) / 2;
        l.next_btn = RECT {
            left: l.footer_bar.right - scale(10, dpi) - scale(76, dpi),
            top: pg_y,
            right: l.footer_bar.right - scale(10, dpi),
            bottom: pg_y + pg_h,
        };
        l.go_btn = RECT {
            left: l.next_btn.left - scale(52, dpi),
            right: l.next_btn.left - gap,
            top: pg_y,
            bottom: pg_y + pg_h,
        };
        let pg_gap = scale(4, dpi);
        l.page_label = RECT {
            left: l.go_btn.left - pg_gap - scale(68, dpi),
            right: l.go_btn.left - pg_gap,
            top: pg_y,
            bottom: pg_y + pg_h,
        };
        l.page_field = RECT {
            left: l.page_label.left - pg_gap - scale(54, dpi),
            right: l.page_label.left - pg_gap,
            top: pg_y,
            bottom: pg_y + pg_h,
        };
        l.prev_btn = RECT {
            left: l.page_field.left - gap - scale(76, dpi),
            top: pg_y,
            right: l.page_field.left - gap,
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
            left: rail + pad,
            top: grid_top,
            right: rail + pad + inner_w,
            bottom: grid_bottom,
        };
        l.grid_viewport = RECT {
            left: l.grid_card.left,
            top: l.grid_card.top + scale(4, dpi),
            right: l.grid_card.right,
            bottom: l.grid_card.bottom,
        };
        l.scrollbar_track = RECT {
            left: l.grid_card.right + scale(10, dpi),
            top: l.grid_viewport.top,
            right: l.grid_card.right + scale(18, dpi),
            bottom: l.grid_viewport.bottom,
        };

        let vp_w = (l.grid_viewport.right - l.grid_viewport.left).max(200);
        let grid_gap = scale(16, dpi);
        let cols = if client_w >= scale(1060,dpi) {
            ((vp_w + grid_gap) / scale(325,dpi)).clamp(4, 6)
        } else if rail > 0 {
            3
        } else {
            ((vp_w + grid_gap) / scale(275,dpi)).clamp(2,3)
        };
        let card_w = ((vp_w - grid_gap * (cols - 1) - scale(4, dpi)) / cols).max(scale(180, dpi));
        let thumb_h = (card_w * 9) / 16;
        let info_h = scale(145, dpi);
        l.cols = cols;
        l.gap = grid_gap;
        l.card_w = card_w;
        l.thumb_h = thumb_h;
        l.card_h = thumb_h + info_h;

        // Position search EDIT inside rounded box
        if visible {
            let ex_pad = scale(10, dpi);
            let edit_h = scale(22, dpi);
            let ey = l.search_box.top + (input_h - edit_h) / 2 + scale(2, dpi);
            unsafe {
                MoveWindow(
                    self.search_edit,
                    l.search_box.left + ex_pad + scale(22, dpi),
                    ey,
                    (l.search_box.right
                        - l.search_box.left
                        - ex_pad * 2
                        - scale(22, dpi)
                        - if l.search_box.right - l.search_box.left > scale(650, dpi) {
                            scale(70, dpi)
                        } else {
                            0
                        })
                    .max(20),
                    edit_h,
                    1,
                );
                let r=l.page_field;
                let margin=scale(4,dpi);
                MoveWindow(self.page_edit,r.left+margin,r.top+margin,r.right-r.left-2*margin,r.bottom-r.top-2*margin,1);
                ShowWindow(self.page_edit, SW_SHOW);
                ShowWindow(self.search_edit, SW_SHOW);
            }
        } else {
            unsafe {
                ShowWindow(self.page_edit, SW_HIDE);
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

    fn card_rects(&self, idx: usize, dpi: u32) -> CardRects {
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
        let btn_top = thumb.bottom + scale(113, dpi);
        let btn_bottom = thumb.bottom + scale(143, dpi);
        let steam_w = scale(76, dpi);
        let btn_gap = scale(8, dpi);
        let steam_btn = RECT {
            left: (card.right - 1 - steam_w).max(card.left + 1),
            right: (card.right - 1).max(card.left + 1),
            top: btn_top,
            bottom: btn_bottom,
        };
        let dl_btn = RECT {
            left: card.left + 1,
            right: (steam_btn.left - btn_gap).max(card.left + 1),
            top: btn_top,
            bottom: btn_bottom,
        };
        CardRects {
            card,
            thumb,
            dl_btn,
            steam_btn,
        }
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
        if point_in_rect(x,y,l.go_btn) {return BrowseHit::JumpPage;}
        if point_in_rect(x, y, l.prev_btn) {
            return BrowseHit::PrevPageBtn;
        }
        if point_in_rect(x, y, l.next_btn) {
            return BrowseHit::NextPageBtn;
        }
        if is_busy && point_in_rect(x, y, l.cancel_btn) {
            return BrowseHit::CancelDownloadBtn;
        }
        if !self.loading && point_in_rect(x, y, l.grid_viewport) {
            if let Some(ref page) = self.page_data {
                for idx in 0..page.items.len() {
                    let r = self.card_rects(idx, dpi);
                    if r.card.bottom < l.grid_viewport.top || r.card.top > l.grid_viewport.bottom {
                        continue;
                    }
                    if point_in_rect(x, y, r.dl_btn) {
                        return BrowseHit::CardDownload(idx);
                    }
                    if point_in_rect(x, y, r.steam_btn) {
                        return BrowseHit::CardSteam(idx);
                    }
                    if point_in_rect(x, y, r.thumb)
                        || (point_in_rect(x, y, r.card) && y < r.dl_btn.top)
                    {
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
            BrowseHit::JumpPage | BrowseHit::None => BrowseAction::None,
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
            BrowseHit::CardDetails(idx) | BrowseHit::CardSteam(idx) => {
                if let Some(item) = self
                    .page_data
                    .as_ref()
                    .and_then(|p| p.items.get(idx))
                    .cloned()
                {
                    if matches!(hit, BrowseHit::CardSteam(_)) { BrowseAction::OpenDetails(item) } else { BrowseAction::Preview(item) }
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
        saved_states: &HashMap<String, bool>,
        active_download_id: Option<&str>,
        is_busy: bool,
        progress_fraction: f32,
        progress_indeterminate: bool,
        progress_phase: f32,
        status_text: &str,
        status_color: COLORREF,
    ) {
        // Snapshot layout rects before mutating thumbnail queue
        let search_box = self.layout.search_box;
        let search_btn = self.layout.search_btn;
        let reset_btn = self.layout.reset_btn;
        let sort_btn = self.layout.sort_btn;
        let days_btn = self.layout.days_btn;
        if self.layout.rail > 0 {
            let rail=self.layout.rail;
            draw_text(hdc, fonts.body_semi, "Filters", RECT {left:scale(22,dpi),right:rail,top:scale(171,dpi),bottom:scale(203,dpi)}, COL_TEXT_PRIMARY, DT_LEFT|DT_SINGLELINE|DT_VCENTER);
            for r in [self.layout.type_btn,self.layout.res_btn,self.layout.cat_btn,self.layout.rating_btn] {
                canvas.fill_stroke_round_rect(r,scale(6,dpi) as f32,COL_INPUT_BG_ARGB,COL_BORDER_ARGB,1.);
            }
        }
        let type_btn = self.layout.type_btn;
        let res_btn = self.layout.res_btn;
        let cat_btn = self.layout.cat_btn;
        let rating_btn = self.layout.rating_btn;
        let total_label = self.layout.total_label;
        let grid_viewport = self.layout.grid_viewport;
        let footer_bar = self.layout.footer_bar;
        let status_progress = self.layout.status_progress;
        let mut status_rect = self.layout.status_text;
        if !is_busy {
            status_rect.top = footer_bar.top;
            status_rect.left = footer_bar.left;
            status_rect.bottom = footer_bar.bottom;
        } else {
            status_rect.right = self.layout.cancel_btn.left - scale(8, dpi);
        }
        let cancel_btn = self.layout.cancel_btn;
        let prev_btn = self.layout.prev_btn;
        let page_label = self.layout.page_label;
        let next_btn = self.layout.next_btn;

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
            &if self.rank == 0 {
                "Sort this page   ▾".into()
            } else {
                format!("{}   ▾", ORDER[self.rank])
            },
            self.hovered == BrowseHit::Rank,
            true,
            dpi,
        );
        let search_icon = RECT {
            left: search_box.left + scale(12, dpi),
            top: search_box.top + scale(12, dpi),
            right: search_box.left + scale(23, dpi),
            bottom: search_box.top + scale(23, dpi),
        };
        canvas.draw_round_rect(search_icon, 5.0, None, Some(argb(255, 178, 184, 188)), 1.6);
        for k in 0..5 {
            canvas.fill_circle(
                (search_icon.right + scale(k, dpi)) as f32,
                (search_icon.bottom + scale(k, dpi)) as f32,
                1.2,
                argb(255, 178, 184, 188),
            );
        }
        if search_box.right - search_box.left > scale(650, dpi) {
            draw_text(
                hdc,
                fonts.micro,
                "Ctrl + K",
                RECT {
                    right: search_box.right - scale(14, dpi),
                    ..search_box
                },
                COL_TEXT_MUTED,
                DT_RIGHT | DT_VCENTER | DT_SINGLELINE,
            );
        }
        let days_active = matches!(self.query.sort, BrowseSort::Trend | BrowseSort::TopRated);
        draw_filter_pill(
            hdc,
            canvas,
            fonts,
            sort_btn,
            &format!("{}   ▾", self.query.sort.short_label()),
            self.hovered == BrowseHit::SortBtn,
            true,
            dpi,
        );
        draw_filter_pill(
            hdc,
            canvas,
            fonts,
            days_btn,
            &format!("{}   ▾", self.query.days.label()),
            self.hovered == BrowseHit::DaysBtn,
            days_active,
            dpi,
        );
        draw_filter_pill(
            hdc,
            canvas,
            fonts,
            type_btn,
            &format!("{}   ▾", self.query.item_type.label()),
            self.hovered == BrowseHit::TypeBtn,
            true,
            dpi,
        );
        draw_filter_pill(
            hdc,
            canvas,
            fonts,
            res_btn,
            &format!("{}   ▾", self.query.resolution.label()),
            self.hovered == BrowseHit::ResBtn,
            true,
            dpi,
        );
        draw_filter_pill(
            hdc,
            canvas,
            fonts,
            cat_btn,
            &format!("{}   ▾", self.query.category.short_label()),
            self.hovered == BrowseHit::CategoryBtn,
            true,
            dpi,
        );
        draw_filter_pill(
            hdc,
            canvas,
            fonts,
            rating_btn,
            &format!("{}   ▾", self.query.rating.label()),
            self.hovered == BrowseHit::RatingBtn,
            true,
            dpi,
        );

        if let Some(ref page) = self
            .page_data
            .as_ref()
            .filter(|_| total_label.right - total_label.left > scale(70, dpi))
        {
            let txt = if total_label.right - total_label.left > scale(245, dpi) {
                format!(
                    "{} wallpapers on Steam",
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
        } else if let Some(item_count) = self.page_data.as_ref().map(|p| p.items.len()) {
            if item_count == 0 {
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

                // Reprioritize unstarted work when the viewport changes without cloning the page.
                let (tw, th) = preview_size(item_count);
                let mut visible_indices = Vec::new();
                let mut to_queue = Vec::new();
                if let Some(ref page) = self.page_data {
                    for (idx, item) in page.items.iter().enumerate() {
                        let r = self.card_rects(idx, dpi);
                        if r.card.bottom < grid_viewport.top || r.card.top > grid_viewport.bottom {
                            continue;
                        }
                        visible_indices.push(idx);
                        if self.needs_thumb(item) {
                            to_queue.push((
                                item.item_id.clone(),
                                item.thumbnail_url(),
                                item.preview_url.clone(),
                            ));
                        }
                    }

                    if let (Some(&first), Some(&last)) =
                        (visible_indices.first(), visible_indices.last())
                    {
                        let near = self.layout.cols as usize;
                        for item in page
                            .items
                            .iter()
                            .skip(last + 1)
                            .take(near)
                            .chain(page.items[..first].iter().rev().take(near))
                        {
                            if self.needs_thumb(item) {
                                to_queue.push((
                                    item.item_id.clone(),
                                    item.thumbnail_url(),
                                    item.preview_url.clone(),
                                ));
                            }
                        }
                    }
                }
                self.pending_thumbs.clear();
                for (id, thumb_url, raw_url) in to_queue {
                    self.queue_thumb_urls(id, thumb_url, raw_url, tw, th);
                }
                self.pump_thumb_workers(hwnd);

                let now = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_secs();
                if let Some(ref page) = self.page_data {
                    for idx in visible_indices {
                        let item = &page.items[idx];
                    let r = self.card_rects(idx, dpi);
                    let card = r.card;
                    let thumb = r.thumb;
                    let dl_btn = r.dl_btn;
                    let steam_btn = r.steam_btn;
                    let hovered_card = matches!(
                        self.hovered,
                        BrowseHit::CardDownload(i)
                            | BrowseHit::CardSteam(i)
                            | BrowseHit::CardDetails(i)
                            if i == idx
                    );
                    let saved_playable = saved_states.get(&item.item_id).copied();
                    let is_this_downloading = active_download_id == Some(item.item_id.as_str());

                    let px = |v| scale(v, dpi);
                    if let Some(hbmp) = self.thumb_cache.get(&item.item_id) {
                        canvas.draw_bitmap_rounded(hbmp, thumb, px(8) as f32);
                    } else {
                        draw_placeholder_thumb(hdc, canvas, thumb, dpi, "", fonts.small);
                    }
                    if hovered_card || is_this_downloading {
                        canvas.stroke_round_rect(thumb, px(8) as f32, COL_BORDER_FOCUS_ARGB, 1.5);
                    }
                    let type_label = item.wallpaper_type();
                    let experimental = matches!(type_label, "SCENE" | "WEB");
                    let playable = matches!(type_label, "VIDEO" | "SCENE" | "WEB");
                    let chip = |text: &str, left: i32, top: i32, bg: u32, fg: COLORREF| {
                        let width = measure_text_width(hdc, fonts.micro, text) + px(14);
                        let badge_r = RECT {
                            left,
                            top,
                            right: (left + width).min(thumb.right - px(8)),
                            bottom: top + px(22),
                        };
                        canvas.fill_round_rect(badge_r, px(5) as f32, bg);
                        draw_text(
                            hdc,
                            fonts.micro,
                            text,
                            badge_r,
                            fg,
                            DT_SINGLELINE | DT_VCENTER | DT_CENTER | DT_NOPREFIX,
                        );
                    };
                    let res_badge = item.resolution_badge();
                    let res_w = res_badge
                        .map(|res| measure_text_width(hdc, fonts.micro, res) + px(14))
                        .unwrap_or(0);
                    let avail_left_w = (thumb.right - thumb.left - px(22) - res_w).max(0);
                    let exp_chip = match type_label {
                        "SCENE" => "SCENE · EXP",
                        "WEB" => "WEB · EXP",
                        other => other,
                    };
                    let display_type = if experimental
                        && measure_text_width(hdc, fonts.micro, exp_chip) + px(14) <= avail_left_w
                    {
                        exp_chip
                    } else {
                        type_label
                    };
                    chip(
                        display_type,
                        thumb.left + px(9),
                        thumb.top + px(9),
                        argb(207, 15, 16, 17),
                        if experimental {
                            rgb(245, 210, 140)
                        } else if playable {
                            COL_TEXT_WHITE
                        } else {
                            COL_WARNING
                        },
                    );
                    if self.hovered == BrowseHit::CardDetails(idx) {
                        chip("▶  Preview",thumb.left+px(9),thumb.bottom-px(32),argb(230,15,16,17),COL_TEXT_WHITE);
                    }
                    if let Some(res) = res_badge {
                        chip(
                            res,
                            (thumb.right - px(9) - res_w).max(thumb.left + px(8)),
                            thumb.top + px(9),
                            argb(224, 34, 72, 65),
                            rgb(212, 245, 235),
                        );
                    }
                    let flags =
                        DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX | DT_END_ELLIPSIS;
                    let row = |a, b, right| RECT {
                        left: card.left + px(1),
                        top: thumb.bottom + px(a),
                        right,
                        bottom: thumb.bottom + px(b),
                    };
                    draw_text(
                        hdc,
                        fonts.body_semi,
                        &item.title,
                        row(6, 48, card.right - px(1)),
                        COL_TEXT_PRIMARY,
                        DT_LEFT | DT_TOP | DT_WORDBREAK | DT_EDITCONTROL | DT_END_ELLIPSIS | DT_NOPREFIX,
                    );
                    let author = {
                        let trimmed = item.author.trim();
                        if trimmed.is_empty() {
                            "Workshop creator"
                        } else {
                            trimmed
                        }
                    };
                    let author_rect = row(48, 68, card.right - px(1));
                    let ago_suffix = age_label(now, item.updated);
                    if ago_suffix.is_empty() {
                        draw_text(
                            hdc,
                            fonts.small,
                            author,
                            author_rect,
                            COL_TEXT_SECONDARY,
                            flags,
                        );
                    } else {
                        let suffix_w = measure_text_width(hdc, fonts.small, &ago_suffix);
                        let max_w = (author_rect.right - author_rect.left).max(0);
                        let avail_author_w = (max_w - suffix_w).max(px(60).min(max_w));
                        let author_w = (measure_text_width(hdc, fonts.small, author) + px(4))
                            .min(avail_author_w);
                        let name_rect = RECT {
                            right: (author_rect.left + author_w).min(author_rect.right),
                            ..author_rect
                        };
                        let time_rect = RECT {
                            left: name_rect.right,
                            ..author_rect
                        };
                        draw_text(
                            hdc,
                            fonts.small,
                            author,
                            name_rect,
                            COL_TEXT_SECONDARY,
                            flags,
                        );
                        if time_rect.right > time_rect.left {
                            draw_text(
                                hdc,
                                fonts.small,
                                &ago_suffix,
                                time_rect,
                                updated_color(now, item.updated),
                                flags,
                            );
                        }
                    }
                    let sep_col = rgb(104, 110, 115);
                    let size_txt = format_bytes(item.file_size);
                    let size_col = size_color(item.file_size);
                    let rating_rect = row(70, 88, card.right - px(1));
                    let vote_word = if item.votes == 1 { "vote" } else { "votes" };
                    let votes_compact = format_compact_count(item.votes);
                    if item.star_rating > 0 {
                        let stars_txt = format!("★ {} / 5", item.star_rating);
                        let votes_txt = format!("  ({votes_compact} {vote_word})");
                        draw_segments(
                            hdc,
                            fonts.micro,
                            rating_rect,
                            &[
                                (&stars_txt, rating_color(item.star_rating)),
                                (&votes_txt, COL_TEXT_SECONDARY),
                                ("  ·  ", sep_col),
                                (&size_txt, size_col),
                            ],
                            px(2),
                        );
                    } else if item.votes > 0 {
                        let votes_txt = format!("{votes_compact} {vote_word}");
                        draw_segments(
                            hdc,
                            fonts.micro,
                            rating_rect,
                            &[
                                ("Unrated", COL_TEXT_MUTED),
                                ("  ·  ", sep_col),
                                (&votes_txt, COL_TEXT_SECONDARY),
                                ("  ·  ", sep_col),
                                (&size_txt, size_col),
                            ],
                            px(2),
                        );
                    } else {
                        draw_segments(
                            hdc,
                            fonts.micro,
                            rating_rect,
                            &[
                                ("Not rated", COL_TEXT_MUTED),
                                ("  ·  ", sep_col),
                                (&size_txt, size_col),
                            ],
                            px(2),
                        );
                    }
                    let subs_txt = format_compact_count(item.subscriptions);
                    let views_txt = format_compact_count(item.views);
                    let favs_txt = format_compact_count(item.favorited);
                    draw_segments(
                        hdc,
                        fonts.micro,
                        row(89, 107, card.right - px(1)),
                        &[
                            (&subs_txt, rgb(122, 224, 192)),
                            (" subs", rgb(142, 168, 160)),
                            ("  ·  ", sep_col),
                            (&views_txt, rgb(125, 196, 255)),
                            (" views", rgb(140, 162, 184)),
                            ("  ·  ", sep_col),
                            (&favs_txt, rgb(248, 146, 178)),
                            (" favs", rgb(184, 144, 158)),
                        ],
                        px(2),
                    );
                    let over = self.hovered == BrowseHit::CardDownload(idx);
                    let dl_pressed = self.pressed == BrowseHit::CardDownload(idx);
                    let (label, color, bg, border) = if is_this_downloading {
                        ("Saving…", COL_WARNING, COL_WARNING_BG_ARGB, COL_WARNING_ARGB)
                    } else if let Some(local_playable) = saved_playable {
                        (
                            if local_playable { "Apply" } else { "Folder" },
                            COL_SUCCESS,
                            if dl_pressed {
                                argb(255, 25, 44, 39)
                            } else if over {
                                argb(255, 42, 72, 64)
                            } else {
                                COL_SUCCESS_BG_ARGB
                            },
                            if over {
                                COL_SUCCESS_ARGB
                            } else {
                                argb(255, 63, 120, 102)
                            },
                        )
                    } else {
                        (
                            if playable { "Download" } else { "Save files" },
                            COL_TEXT_PRIMARY,
                            if dl_pressed {
                                COL_ACCENT_SOFT_ARGB
                            } else if over {
                                COL_SURFACE_HOVER_ARGB
                            } else {
                                COL_SURFACE_ALT_ARGB
                            },
                            if over {
                                COL_BORDER_FOCUS_ARGB
                            } else {
                                COL_BORDER_ARGB
                            },
                        )
                    };
                    canvas.fill_stroke_round_rect(dl_btn, px(6) as f32, bg, border, 1.0);
                    draw_text(
                        hdc,
                        fonts.small_semi,
                        label,
                        dl_btn,
                        color,
                        DT_SINGLELINE | DT_VCENTER | DT_CENTER,
                    );
                    let steam_over = self.hovered == BrowseHit::CardSteam(idx);
                    let steam_pressed = self.pressed == BrowseHit::CardSteam(idx);
                    canvas.fill_stroke_round_rect(
                        steam_btn,
                        px(6) as f32,
                        if steam_pressed {
                            COL_ACCENT_SOFT_ARGB
                        } else if steam_over {
                            COL_SURFACE_HOVER_ARGB
                        } else {
                            COL_INPUT_BG_ARGB
                        },
                        if steam_over {
                            COL_BORDER_FOCUS_ARGB
                        } else {
                            COL_BORDER_ARGB
                        },
                        1.0,
                    );
                    draw_text(
                        hdc,
                        fonts.small_semi,
                        "Steam ↗",
                        steam_btn,
                        if steam_over {
                            COL_TEXT_PRIMARY
                        } else {
                            COL_TEXT_SECONDARY
                        },
                        DT_SINGLELINE | DT_VCENTER | DT_CENTER,
                    );
                    }
                }

                unsafe {
                    SelectClipRgn(hdc, null_mut());
                }
            }
        }

        canvas.fill_round_rect(
            RECT {
                bottom: footer_bar.top + 1,
                ..footer_bar
            },
            0.5,
            COL_BORDER_SUBTLE_ARGB,
        );
        // Live progress inside footer
        let pr = scale(3, dpi) as f32;
        if is_busy {
            canvas.fill_round_rect(status_progress, pr, COL_INPUT_BG_ARGB);
        }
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
        } else if is_busy && progress_fraction > 0.01 {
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
            &if !is_busy && status_text == "Click artwork to preview. Esc closes the preview." {
                match self.hovered {
                    BrowseHit::CardDetails(i)
                    | BrowseHit::CardDownload(i)
                    | BrowseHit::CardSteam(i) => self
                        .page_data
                        .as_ref()
                        .and_then(|p| p.items.get(i))
                        .map(|v| match v.wallpaper_type() {
                            "SCENE" => format!("{}  ·  Experimental Scene (silent 2D loop)", v.title),
                            "WEB" => format!("{}  ·  Experimental Web (silent HTML loop)", v.title),
                            _ => v.title.clone(),
                        })
                        .unwrap_or_default(),
                    _ => status_text.to_owned(),
                }
            } else {
                status_text.to_owned()
            },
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
        let focused=unsafe {windows_sys::Win32::UI::Input::KeyboardAndMouse::GetFocus()==self.page_edit};
        canvas.fill_stroke_round_rect(self.layout.page_field,scale(6,dpi) as f32,COL_INPUT_BG_ARGB,
            if focused {COL_BORDER_FOCUS_ARGB} else {COL_BORDER_ARGB},1.);
        draw_sec_btn(hdc,canvas,fonts,self.layout.go_btn,"Go",self.hovered==BrowseHit::JumpPage,
            self.pressed==BrowseHit::JumpPage,dpi);
        draw_text(
            hdc,
            fonts.small_semi,
            &format!("/ {tot_p}"),
            page_label,
            COL_TEXT_SECONDARY,
            DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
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
        COL_TEXT_SECONDARY
    };
    if hovered && enabled {
        canvas.fill_stroke_round_rect(rect, scale(5, dpi) as f32, bg, border, 1.0);
    }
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

fn draw_segments(hdc: HDC, font: HFONT, rect: RECT, segments: &[(&str, COLORREF)], pad: i32) {
    let mut x = rect.left;
    let flags = DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX | DT_END_ELLIPSIS;
    for &(text, color) in segments {
        if text.is_empty() || x >= rect.right {
            break;
        }
        let w = measure_text_width(hdc, font, text);
        let seg_rect = RECT {
            left: x,
            right: (x + w + pad).min(rect.right),
            ..rect
        };
        draw_text(hdc, font, text, seg_rect, color, flags);
        x += w;
    }
}

fn rating_color(stars: u32) -> COLORREF {
    match stars {
        4..=5 => rgb(250, 204, 21),
        3 => rgb(234, 179, 88),
        1..=2 => rgb(235, 148, 114),
        _ => COL_TEXT_MUTED,
    }
}

fn size_color(bytes: u64) -> COLORREF {
    const MB: u64 = 1024 * 1024;
    if bytes >= 1024 * MB {
        rgb(245, 152, 114)
    } else if bytes >= 250 * MB {
        rgb(234, 192, 122)
    } else {
        rgb(152, 198, 224)
    }
}

fn updated_color(now: u64, updated: u64) -> COLORREF {
    if updated == 0 {
        return COL_TEXT_MUTED;
    }
    let days = now.saturating_sub(updated) / 86400;
    if days <= 1 {
        rgb(154, 214, 186)
    } else if days <= 6 {
        rgb(164, 178, 192)
    } else {
        COL_TEXT_MUTED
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
    format!("  ·  Updated {ago}")
}
#[cfg(test)]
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
    fn stat_colors_are_intuitive() {
        assert_eq!(rating_color(5), rgb(250, 204, 21));
        assert_eq!(rating_color(4), rgb(250, 204, 21));
        assert_eq!(rating_color(3), rgb(234, 179, 88));
        assert_eq!(rating_color(1), rgb(235, 148, 114));
        assert_eq!(rating_color(0), COL_TEXT_MUTED);
        const MB: u64 = 1024 * 1024;
        assert_eq!(size_color(50 * MB), rgb(152, 198, 224));
        assert_eq!(size_color(300 * MB), rgb(234, 192, 122));
        assert_eq!(size_color(1200 * MB), rgb(245, 152, 114));
        assert_eq!(updated_color(1_000_000, 0), COL_TEXT_MUTED);
        assert_eq!(updated_color(1_000_000, 1_000_000 - 86_400), rgb(154, 214, 186));
        assert_eq!(updated_color(1_000_000, 1_000_000 - 3 * 86_400), rgb(164, 178, 192));
        assert_eq!(updated_color(1_000_000, 1_000_000 - 10 * 86_400), COL_TEXT_MUTED);
    }
    #[test]
    fn age_formats_relative_time() {
        assert_eq!(age_label(1_000_000, 0), "");
        assert_eq!(age_label(1_000_000, 1_000_000), "  ·  Updated today");
        assert_eq!(age_label(1_000_000, 1_000_000 - 86_400), "  ·  Updated yesterday");
        assert_eq!(age_label(1_000_000, 1_000_000 - 3 * 86_400), "  ·  Updated 3d ago");
        assert_eq!(age_label(10_000_000, 10_000_000 - 90 * 86_400), "  ·  Updated 3mo ago");
        assert_eq!(age_label(50_000_000, 50_000_000 - 400 * 86_400), "  ·  Updated 1y ago");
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

#[cfg(test)]
mod responsive_tests {
    #[test]
    fn preview_budget() {
        for count in [1, 18, 24, 30, 48, 100, 256] {
            let (w, h) = super::preview_size(count);
            assert!(w as usize * h as usize * count * 4 <= super::BITMAP_BUDGET);
            if count <= 30 {
                assert_eq!((w, h), (320, 180));
            }
        }
    }

    use super::*;
    #[test]
    fn page_entry_checks_bounds_and_loading() {
        let mut state=BrowseState::new(null_mut(),null_mut());
        assert_eq!(state.target_page("1"),None);
        state.page_data=Some(BrowsePage {items:vec![],total_pages:1000,current_page:1,total_count:20000});
        for v in ["","0","1001","-1","oops","4294967296"] { assert_eq!(state.target_page(v),None); }
        assert_eq!(state.target_page(" 57 "),Some(57));
        assert_eq!(state.target_page("1000"),Some(1000));
        state.loading=true;
        assert_eq!(state.target_page("1"),None);
    }

    #[test]
    fn actions_remain_on_screen() {
        for dpi in [96, 120, 144, 192] {
            for width in [704, 744, 790, 920, 955, 1059, 1060, 1224, 1536, 1920, 2560, 3440] {
                let mut state = BrowseState::new(null_mut(), null_mut());
                let w = scale(width, dpi);
                state.recompute_layout(w, scale(750, dpi), scale(66, dpi), dpi, false);
                let l = &state.layout;
                assert!(
                    l.page_label.right - l.page_label.left >= scale(68, dpi),
                    "page_label too tight at {width} {dpi}"
                );
                assert!(l.page_field.right < l.page_label.left);
                assert!(l.page_label.right < l.go_btn.left);
                if width >= 920 {assert!(l.rail>0 && l.cols >= 3); }
                if width >= 1060 { assert!(l.cols >= 4); }
                let controls = [
                    l.search_box,
                    l.search_btn,
                    l.reset_btn,
                    l.rank_btn,
                    l.sort_btn,
                    l.days_btn,
                    l.type_btn,
                    l.res_btn,
                    l.cat_btn,
                    l.rating_btn,
                    l.prev_btn,l.page_field,l.page_label,l.go_btn,l.next_btn,
                ];
                for (idx, a) in controls.iter().enumerate() {
                    assert!(a.left >= 0 && a.right <= w && a.right > a.left);
                    for b in &controls[idx + 1..] {
                        assert!(
                            a.right <= b.left
                                || a.left >= b.right
                                || a.bottom <= b.top
                                || a.top >= b.bottom,
                            "{width} {dpi} {idx}"
                        );
                    }
                }
                let last = state.card_rects((l.cols - 1) as usize, dpi);
                assert!(
                    last.card.right <= l.grid_viewport.right
                        && last.dl_btn.left >= last.card.left
                        && last.dl_btn.right <= last.steam_btn.left
                        && last.steam_btn.right <= last.card.right
                        && last.steam_btn.bottom <= last.card.bottom
                        && last.dl_btn.bottom <= last.card.bottom
                );
                if width == 1920 {
                    assert_eq!(l.cols, 5);
                }
                if width == 1536 {
                    assert_eq!(l.cols, 4);
                }
                if width == 3440 {
                    assert_eq!(l.cols, 6);
                }
            }
        }
    }

    #[test]
    fn portrait_layout_stays_on_screen() {
        for dpi in [96, 120, 144, 192] {
            let mut state = BrowseState::new(null_mut(), null_mut());
            let w = scale(720, dpi);
            let h = scale(1280, dpi);
            state.recompute_layout(w, h, scale(66, dpi), dpi, false);
            let l = &state.layout;
            assert_eq!(l.rail, 0);
            assert_eq!(l.cols, 2);
            assert!(l.grid_viewport.bottom > l.grid_viewport.top);
            assert!(l.page_label.right < l.go_btn.left && l.go_btn.right <= w);
        }
    }
}
