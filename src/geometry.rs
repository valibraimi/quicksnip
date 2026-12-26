use windows::Win32::Foundation::RECT;

const MIN_SELECTION: i32 = 4;
const MIN_VIDEO_WIDTH: i32 = 160;
const MIN_VIDEO_HEIGHT: i32 = 64;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Point {
    pub x: i32,
    pub y: i32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl Rect {
    pub fn covering(a: Point, b: Point) -> Self {
        Self {
            left: a.x.min(b.x),
            top: a.y.min(b.y),
            right: a.x.max(b.x) + 1,
            bottom: a.y.max(b.y) + 1,
        }
    }

    pub fn width(self) -> i32 {
        self.right - self.left
    }

    pub fn height(self) -> i32 {
        self.bottom - self.top
    }

    pub fn is_click(self) -> bool {
        self.width() < MIN_SELECTION && self.height() < MIN_SELECTION
    }

    pub fn grown(self, by: i32) -> Self {
        Self {
            left: self.left - by,
            top: self.top - by,
            right: self.right + by,
            bottom: self.bottom + by,
        }
    }

    pub fn moved(self, x: i32, y: i32) -> Self {
        Self {
            left: self.left + x,
            top: self.top + y,
            right: self.right + x,
            bottom: self.bottom + y,
        }
    }

    pub fn fitted_for_video(self, bounds: Self) -> Self {
        let (left, right) = video_span(
            (self.left, self.right),
            (bounds.left, bounds.right),
            MIN_VIDEO_WIDTH,
        );
        let (top, bottom) = video_span(
            (self.top, self.bottom),
            (bounds.top, bounds.bottom),
            MIN_VIDEO_HEIGHT,
        );
        Self {
            left,
            top,
            right,
            bottom,
        }
    }

    pub fn label_corner(self, size: (i32, i32), gap: i32, bounds: Self) -> Self {
        let (width, height) = size;
        let below = self.bottom + gap;
        let above = self.top - gap - height;
        let top = if below + height <= bounds.bottom {
            below
        } else if above >= bounds.top {
            above
        } else {
            self.bottom.min(bounds.bottom) - gap - height
        };
        let left = (self.right.min(bounds.right) - width).max(bounds.left);
        Self {
            left,
            top,
            right: left + width,
            bottom: top + height,
        }
    }

    pub fn union(self, other: Self) -> Self {
        Self {
            left: self.left.min(other.left),
            top: self.top.min(other.top),
            right: self.right.max(other.right),
            bottom: self.bottom.max(other.bottom),
        }
    }

    pub fn clamped(self, width: i32, height: i32) -> Self {
        Self {
            left: self.left.clamp(0, width),
            top: self.top.clamp(0, height),
            right: self.right.clamp(0, width),
            bottom: self.bottom.clamp(0, height),
        }
    }
}

fn video_span(span: (i32, i32), bounds: (i32, i32), shortest: i32) -> (i32, i32) {
    let (low, high) = bounds;
    let start = span.0.clamp(low, high);
    let end = span.1.clamp(low, high);
    let length = (end - start).max(shortest).min(high - low);
    let even = (length + 1) & !1;
    let length = if even > high - low { even - 2 } else { even };
    let start = start.min(high - length);
    (start, start + length)
}

impl From<RECT> for Rect {
    fn from(rect: RECT) -> Self {
        Self {
            left: rect.left,
            top: rect.top,
            right: rect.right,
            bottom: rect.bottom,
        }
    }
}

impl From<Rect> for RECT {
    fn from(rect: Rect) -> Self {
        Self {
            left: rect.left,
            top: rect.top,
            right: rect.right,
            bottom: rect.bottom,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(left: i32, top: i32, right: i32, bottom: i32) -> Rect {
        Rect {
            left,
            top,
            right,
            bottom,
        }
    }

    #[test]
    fn selection_is_the_same_in_every_drag_direction() {
        let expected = rect(10, 20, 31, 41);
        for (a, b) in [
            ((10, 20), (30, 40)),
            ((30, 40), (10, 20)),
            ((30, 20), (10, 40)),
            ((10, 40), (30, 20)),
        ] {
            let selection = Rect::covering(Point { x: a.0, y: a.1 }, Point { x: b.0, y: b.1 });
            assert_eq!(selection, expected);
        }
    }

    #[test]
    fn selection_reaches_the_last_screen_pixel() {
        let selection = Rect::covering(Point { x: 0, y: 0 }, Point { x: 1919, y: 1079 });
        assert_eq!((selection.width(), selection.height()), (1920, 1080));
    }

    #[test]
    fn only_tiny_selections_count_as_clicks() {
        assert!(rect(5, 5, 6, 6).is_click());
        assert!(!rect(5, 5, 200, 6).is_click());
        assert!(!rect(5, 5, 9, 9).is_click());
    }

    #[test]
    fn clamping_keeps_the_selection_on_screen() {
        assert_eq!(rect(-5, -5, 200, 50).clamped(100, 100), rect(0, 0, 100, 50));
    }

    #[test]
    fn video_areas_are_even_and_stay_on_the_monitor() {
        let monitor = rect(-1920, 0, 0, 1080);
        assert_eq!(
            rect(-501, 10, -100, 211).fitted_for_video(monitor),
            rect(-501, 10, -99, 212)
        );
        assert_eq!(
            rect(-401, 879, 300, 1080).fitted_for_video(monitor),
            rect(-402, 878, 0, 1080)
        );
        assert_eq!(monitor.fitted_for_video(monitor), monitor);
        assert_eq!(
            rect(0, 0, 1366, 767).fitted_for_video(rect(0, 0, 1366, 767)),
            rect(0, 0, 1366, 766)
        );
    }

    #[test]
    fn tiny_video_areas_grow_to_an_encodable_size() {
        let monitor = rect(0, 0, 1920, 1080);
        assert_eq!(
            rect(1900, 1070, 1920, 1080).fitted_for_video(monitor),
            rect(1760, 1016, 1920, 1080)
        );
    }

    #[test]
    fn labels_go_below_then_above_then_inside() {
        let monitor = rect(0, 0, 1000, 800);
        let place = |area: Rect| area.label_corner((100, 30), 10, monitor);
        assert_eq!(place(rect(200, 200, 600, 500)), rect(500, 510, 600, 540));
        assert_eq!(place(rect(200, 200, 600, 790)), rect(500, 160, 600, 190));
        assert_eq!(place(monitor), rect(900, 760, 1000, 790));
        assert_eq!(place(rect(0, 200, 50, 300)), rect(0, 310, 100, 340));
    }

    #[test]
    fn union_covers_both_rects() {
        assert_eq!(
            rect(0, 5, 10, 10).union(rect(5, 0, 20, 8)),
            rect(0, 0, 20, 10)
        );
    }
}
