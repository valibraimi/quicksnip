use windows::Win32::Foundation::RECT;

const MIN_SELECTION: i32 = 4;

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
    fn union_covers_both_rects() {
        assert_eq!(
            rect(0, 5, 10, 10).union(rect(5, 0, 20, 8)),
            rect(0, 0, 20, 10)
        );
    }
}
