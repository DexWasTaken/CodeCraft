//! How the editor is divided: one view, two side by side, three with a wide one on top or at the
//! bottom, or four with one in each corner.
//!
//! Views are numbered: 0 is left and 1 right. With three, 2 is the wide one; with four, 0 and 1 are the
//! top row and 2 and 3 the bottom one.

use egui::{Pos2, Rect, Vec2, pos2};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Layout {
    #[default]
    One,
    Two,
    Top,
    Bottom,
    Four,
}

impl Layout {
    pub const ALL: [(Layout, &str); 5] = [
        (Layout::One, "One view"),
        (Layout::Two, "Left and right"),
        (Layout::Top, "Left, right and top"),
        (Layout::Bottom, "Left, right and bottom"),
        (Layout::Four, "One in each corner"),
    ];

    pub fn count(self) -> usize {
        match self {
            Layout::One => 1,
            Layout::Two => 2,
            Layout::Top | Layout::Bottom => 3,
            Layout::Four => 4,
        }
    }

    /// Where `view` goes in `area`, with the dividers crossing at `at` and half a `gap` kept free on
    /// each side of them.
    pub fn rect(self, area: Rect, at: Pos2, gap: f32, view: usize) -> Rect {
        let mut rect = area;
        let wide = view == 2 && self != Layout::Four;
        if self != Layout::One && !wide {
            if view.is_multiple_of(2) {
                rect.max.x = at.x - gap / 2.0;
            } else {
                rect.min.x = at.x + gap / 2.0;
            }
        }
        let top = match self {
            Layout::One | Layout::Two => return rect,
            Layout::Top => wide,
            Layout::Bottom => !wide,
            Layout::Four => view < 2,
        };
        if top {
            rect.max.y = at.y - gap / 2.0;
        } else {
            rect.min.y = at.y + gap / 2.0;
        }
        rect
    }

    /// The dividers that meet at `at`: the upright one and the level one.
    pub fn dividers(self, area: Rect, at: Pos2) -> (Option<Rect>, Option<Rect>) {
        let upright = |top, bottom| Some(Rect::from_min_max(pos2(at.x, top), pos2(at.x, bottom)));
        let level = Some(Rect::from_min_max(pos2(area.left(), at.y), pos2(area.right(), at.y)));
        match self {
            Layout::One => (None, None),
            Layout::Two => (upright(area.top(), area.bottom()), None),
            Layout::Top => (upright(at.y, area.bottom()), level),
            Layout::Bottom => (upright(area.top(), at.y), level),
            Layout::Four => (upright(area.top(), area.bottom()), level),
        }
    }

    /// Where the dividers cross when they are at these shares of the width and height.
    pub fn cross(area: Rect, share: Vec2) -> Pos2 {
        (area.min + area.size() * share).round()
    }

    /// The views that stay when changing to `to`, in their new order, when `view` has the keyboard: that
    /// one always stays, in the place nearest to its old one.
    pub fn keep(self, to: Layout, view: usize) -> Vec<usize> {
        let count = to.count();
        let mut kept: Vec<usize> = (0..self.count().min(count)).collect();
        let place = if count == 3 { 2 } else { view % count };
        if view >= count
            && let Some(k) = kept.get_mut(place)
        {
            *k = view;
        }
        kept
    }

    /// The layout once only the views `left` are left, and those in their new order. What is next to a
    /// closed view grows into its place.
    pub fn without_closed(self, mut left: Vec<usize>) -> (Layout, Vec<usize>) {
        if left.len() == self.count() {
            return (self, left);
        }
        let layout = match left.len() {
            0 | 1 => Layout::One,
            2 => {
                left.sort_by_key(|v| v % 2);
                Layout::Two
            }
            _ => {
                // One corner closed: the other one in its row gets the whole row.
                let layout = if left.contains(&0) && left.contains(&1) {
                    Layout::Bottom
                } else {
                    Layout::Top
                };
                if layout == Layout::Top {
                    left.rotate_left(1);
                }
                layout
            }
        };
        (layout, left)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn views_fill_the_area_without_overlap() {
        let area = Rect::from_min_max(pos2(10.0, 20.0), pos2(110.0, 220.0));
        let at = Layout::cross(area, Vec2::new(0.3, 0.6));
        for (layout, _) in Layout::ALL {
            let rects: Vec<Rect> = (0..layout.count()).map(|v| layout.rect(area, at, 0.0, v)).collect();
            assert_eq!(rects.iter().map(|r| r.area()).sum::<f32>(), area.area(), "{layout:?}");
            for (i, a) in rects.iter().enumerate() {
                assert!(area.contains_rect(*a));
                assert!(rects[i + 1..].iter().all(|b| !a.intersect(*b).is_positive()), "{layout:?}");
            }
        }
    }

    #[test]
    fn the_view_in_use_survives_a_smaller_layout() {
        assert_eq!(Layout::One.keep(Layout::Four, 0), [0]);
        assert_eq!(Layout::Four.keep(Layout::Two, 1), [0, 1]);
        assert_eq!(Layout::Four.keep(Layout::Two, 2), [2, 1]);
        assert_eq!(Layout::Four.keep(Layout::Two, 3), [0, 3]);
        assert_eq!(Layout::Four.keep(Layout::Top, 3), [0, 1, 3]);
        assert_eq!(Layout::Two.keep(Layout::One, 1), [1]);
        assert_eq!(Layout::Top.keep(Layout::Bottom, 2), [0, 1, 2]);
    }

    #[test]
    fn closing_a_view_gives_its_place_to_the_one_next_to_it() {
        assert_eq!(Layout::Four.without_closed(vec![1, 2, 3]), (Layout::Top, vec![2, 3, 1]));
        assert_eq!(Layout::Four.without_closed(vec![0, 2, 3]), (Layout::Top, vec![2, 3, 0]));
        assert_eq!(Layout::Four.without_closed(vec![0, 1, 3]), (Layout::Bottom, vec![0, 1, 3]));
        assert_eq!(Layout::Four.without_closed(vec![1, 2]), (Layout::Two, vec![2, 1]));
        assert_eq!(Layout::Bottom.without_closed(vec![1, 2]), (Layout::Two, vec![2, 1]));
        assert_eq!(Layout::Two.without_closed(vec![1]), (Layout::One, vec![1]));
        assert_eq!(Layout::Two.without_closed(vec![0, 1]), (Layout::Two, vec![0, 1]));
    }
}
