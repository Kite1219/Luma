use crate::theme::{argb, scale, GpCanvas};
use windows_sys::Win32::Foundation::RECT;

pub struct Scrollbar {
    track: RECT,
    pub thumb: RECT,
    max: i32,
    travel: i32,
}
impl Scrollbar {
    pub fn new(track: RECT, offset: i32, max: i32, dpi: u32) -> Option<Self> {
        let height = track.bottom - track.top;
        if max <= 0 || height < 2 || track.right <= track.left {
            return None;
        }
        let size = ((height as i64 * height as i64 / (height as i64 + max as i64)) as i32)
            .clamp(scale(28, dpi).min(height - 1), height - 1);
        let travel = height - size;
        let top = track.top + ratio(offset.clamp(0, max), travel, max);
        Some(Self {
            track,
            thumb: RECT {
                top,
                bottom: top + size,
                ..track
            },
            max,
            travel,
        })
    }
    pub fn hit(&self, x: i32, y: i32, dpi: u32) -> bool {
        let margin = scale(6, dpi);
        x >= self.track.left - margin
            && x < self.track.right + margin
            && y >= self.track.top
            && y < self.track.bottom
    }
    pub fn offset(&self, y: i32, grab: i32) -> i32 {
        ratio(
            (y - grab - self.track.top).clamp(0, self.travel),
            self.max,
            self.travel,
        )
    }
    pub fn draw(&self, canvas: &GpCanvas, dpi: u32, dragging: bool) {
        let r = scale(4, dpi) as f32;
        canvas.fill_round_rect(self.track, r, argb(255, 33, 35, 37));
        canvas.fill_round_rect(
            self.thumb,
            r,
            if dragging {
                argb(255, 159, 212, 195)
            } else {
                argb(255, 102, 107, 110)
            },
        );
    }
}
fn ratio(x: i32, num: i32, den: i32) -> i32 {
    ((x as i64 * num as i64 + den as i64 / 2) / den as i64) as i32
}
#[cfg(test)]
mod tests {
    use super::*;
    const TRACK: RECT = RECT {
        left: 100,
        right: 108,
        top: 180,
        bottom: 948,
    };
    #[test]
    fn drag_preserves_grab_and_hits_both_ends() {
        for max in [1, 542, 1250, 100000] {
            let bar = Scrollbar::new(TRACK, max / 2, max, 96).unwrap();
            let grab = (bar.thumb.bottom - bar.thumb.top) / 2;
            assert!(bar.hit(97, 450, 96));
            assert!(!bar.hit(80, 450, 96));
            assert_eq!(bar.offset(-100, grab), 0);
            assert_eq!(bar.offset(2000, grab), max);
            assert_eq!(
                bar.offset(TRACK.top + bar.travel / 2 + grab, grab),
                ratio(bar.travel / 2, max, bar.travel)
            );
            assert_eq!(
                Scrollbar::new(TRACK, max, max, 96).unwrap().thumb.bottom,
                TRACK.bottom
            );
        }
    }
    #[test]
    fn hidden_for_empty_or_collapsed_views() {
        assert!(Scrollbar::new(TRACK, 0, 0, 96).is_none());
        assert!(Scrollbar::new(
            RECT {
                bottom: 180,
                ..TRACK
            },
            0,
            3,
            96
        )
        .is_none());
    }
}
