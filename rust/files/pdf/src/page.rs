//! What a caller needs to place a highlight on a page.

use crate::value::ObjectId;

/// A rectangle in default user space, corners in order.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Rect {
    pub left: f64,
    pub bottom: f64,
    pub right: f64,
    pub top: f64,
}

impl Rect {
    /// From two opposite corners in either order.
    pub(crate) fn between([x1, y1, x2, y2]: [f64; 4]) -> Self {
        Self {
            left: x1.min(x2),
            bottom: y1.min(y2),
            right: x1.max(x2),
            top: y1.max(y2),
        }
    }

    pub(crate) fn has_area(self) -> bool {
        self.right > self.left && self.top > self.bottom
    }

    /// The part inside `other`, if there is any.
    pub(crate) fn within(self, other: Self) -> Option<Self> {
        let found = Self {
            left: self.left.max(other.left),
            bottom: self.bottom.max(other.bottom),
            right: self.right.min(other.right),
            top: self.top.min(other.top),
        };
        found.has_area().then_some(found)
    }

    pub(crate) fn corners(self) -> [f64; 4] {
        [self.left, self.bottom, self.right, self.top]
    }
}

/// A page as the file states it, inheritance resolved. Boxes are in default
/// user space, whose unit is `user_unit` points; `rotate` turns the page
/// clockwise when it is shown.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Page {
    /// From zero, in the order shown.
    pub number: usize,
    /// The page's object.
    pub id: ObjectId,
    pub media: Rect,
    /// Cut to the media box, which readers show no further than.
    pub crop: Rect,
    /// 0, 90, 180 or 270.
    pub rotate: u16,
    pub user_unit: f64,
}
