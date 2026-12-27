// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! Rectangles of the overlay, shared by its layers and both compositors.

/// Pixels at even positions and sizes: one chroma sample covers 2x2 of them.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Rect {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}
impl Rect {
    /// The smallest even-aligned rectangle around `[x, y, width, height]`,
    /// clipped to the frame; empty when nothing of it is visible.
    pub fn around([x, y, width, height]: [f32; 4], frame: (u32, u32)) -> Self {
        let low = |v: f32| (v.floor().max(0.) as u32) & !1;
        let high = |v: f32, limit: u32| ((v.ceil().max(0.) as u32).min(limit) + 1) & !1;
        let (x0, y0) = (low(x), low(y));
        let (x1, y1) = (high(x + width, frame.0), high(y + height, frame.1));
        Self {
            x: x0,
            y: y0,
            width: x1.min(frame.0).saturating_sub(x0),
            height: y1.min(frame.1).saturating_sub(y0),
        }
    }
    pub fn frame((width, height): (u32, u32)) -> Self {
        Self {
            x: 0,
            y: 0,
            width,
            height,
        }
    }
    pub fn is_empty(&self) -> bool {
        self.width == 0 || self.height == 0
    }
    pub fn area(&self) -> u64 {
        u64::from(self.width) * u64::from(self.height)
    }
    pub fn right(&self) -> u32 {
        self.x + self.width
    }
    pub fn bottom(&self) -> u32 {
        self.y + self.height
    }
    pub fn intersection(&self, other: &Self) -> Self {
        let (x, y) = (self.x.max(other.x), self.y.max(other.y));
        Self {
            x,
            y,
            width: self.right().min(other.right()).saturating_sub(x),
            height: self.bottom().min(other.bottom()).saturating_sub(y),
        }
    }
    pub fn union(&self, other: &Self) -> Self {
        let (x, y) = (self.x.min(other.x), self.y.min(other.y));
        Self {
            x,
            y,
            width: self.right().max(other.right()) - x,
            height: self.bottom().max(other.bottom()) - y,
        }
    }
}

/// At most this many rectangles leave a layer set, like the companion's ABI.
pub const MAX_RECTS: usize = 8;

/// Covers `rects` without overlap: a pixel must never be blended twice.
pub fn disjoint(rects: impl IntoIterator<Item = Rect>) -> Vec<Rect> {
    let mut result: Vec<Rect> = Vec::new();
    for mut rect in rects.into_iter().filter(|r| !r.is_empty()) {
        // Growing can reach a rectangle that was clear before.
        while let Some(at) = result
            .iter()
            .position(|other| !other.intersection(&rect).is_empty())
        {
            rect = rect.union(&result.swap_remove(at));
        }
        result.push(rect);
    }
    if result.len() > MAX_RECTS {
        let all = result.iter().skip(1).fold(result[0], |a, b| a.union(b));
        result = vec![all];
    }
    result.sort_by_key(|r| (r.y, r.x));
    result
}
