// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! Independent overlay layers: the request toast, each operation card, the
//! pause mark, and a full-frame card on its backdrop. A layer keeps its pixels until its own
//! content changes, so moving, hiding or replacing one never redraws the
//! others. The composed image is repaired only where something changed, and
//! the encoder path learns which rectangles to convert and which to blend.

pub(crate) use crate::cast_compositor::area::{Rect, disjoint};
use crate::experimental_libav::live_audio::composite::{OverlayRegions, Panel};

/// One layer's own premultiplied RGBA, `rect.width * rect.height` pixels.
#[derive(Clone)]
pub(crate) struct Layer<K> {
    /// Everything its pixels depend on, without the position.
    pub key: K,
    pub rect: Rect,
    pub pixels: std::sync::Arc<Vec<u8>>,
    /// The blurred picture behind it, in its present place.
    pub panel: Option<Panel>,
}

/// Bottom to top. `K` identifies content; slots identify layers.
pub(crate) struct Layers<K> {
    frame: (u32, u32),
    slots: Vec<Option<Layer<K>>>,
    /// The composed image, premultiplied RGBA at the frame size.
    pub rgba: Vec<u8>,
}
impl<K: PartialEq> Layers<K> {
    pub fn new(frame: (u32, u32), slots: usize) -> Self {
        Self {
            frame,
            slots: (0..slots).map(|_| None).collect(),
            rgba: vec![0; frame.0 as usize * frame.1 as usize * 4],
        }
    }

    /// The cached pixels of a slot when they still show `key`.
    pub fn cached(&self, slot: usize, key: &K) -> Option<&Layer<K>> {
        self.slots[slot].as_ref().filter(|layer| layer.key == *key)
    }

    /// Replaces every slot and repairs the composed image. Returns the
    /// damaged rectangles, old and new places of a moved layer included.
    pub fn replace(&mut self, next: Vec<Option<Layer<K>>>) -> Vec<Rect> {
        assert_eq!(next.len(), self.slots.len());
        let mut damage = Vec::new();
        for (old, new) in self.slots.iter().zip(&next) {
            let same = match (old, new) {
                (Some(a), Some(b)) => {
                    a.rect == b.rect && std::sync::Arc::ptr_eq(&a.pixels, &b.pixels)
                }
                (None, None) => true,
                _ => false,
            };
            if !same {
                damage.extend(old.iter().chain(new).map(|layer| layer.rect));
            }
        }
        self.slots = next;
        let damage = disjoint(damage);
        for rect in &damage {
            self.repair(rect);
        }
        damage
    }

    /// Where the composed image is not empty.
    pub fn visible(&self) -> Vec<Rect> {
        disjoint(self.slots.iter().flatten().map(|layer| layer.rect))
    }

    /// What the encoder path blurs before it blends the image.
    pub fn panels(&self) -> impl Iterator<Item = Panel> {
        let panels = self.slots.iter().flatten().filter_map(|layer| layer.panel);
        apart(panels).into_iter()
    }

    /// Draws the layers in `slots` onto `target`, an image of exactly `window`.
    pub fn part(&self, target: &mut [u8], window: Rect, slots: std::ops::Range<usize>) {
        for layer in self.slots[slots].iter().flatten() {
            paint(layer, target, &window, &window);
        }
    }

    fn repair(&mut self, rect: &Rect) {
        let frame = Rect::frame(self.frame);
        let stride = frame.width as usize * 4;
        let bytes = rect.width as usize * 4;
        for row in rect.y..rect.bottom() {
            let at = row as usize * stride + rect.x as usize * 4;
            self.rgba[at..at + bytes].fill(0);
        }
        for layer in self.slots.iter().flatten() {
            paint(layer, &mut self.rgba, &frame, rect);
        }
    }
}

/// Compositors accept a few panels, and none that overlap: then the lower
/// layer keeps its blur.
pub(super) fn apart(panels: impl Iterator<Item = Panel>) -> Vec<Panel> {
    let area = |[x, y, width, height]: [u32; 4]| Rect {
        x,
        y,
        width,
        height,
    };
    let mut kept: Vec<Panel> = Vec::new();
    for panel in panels {
        let free = |other: &Panel| (area(other.area).intersection(&area(panel.area))).is_empty();
        if kept.len() < OverlayRegions::MAX_PANELS && kept.iter().all(free) {
            kept.push(panel);
        }
    }
    kept
}

/// The part of `layer` inside `clip`, onto `target` which covers `window`.
fn paint<K>(layer: &Layer<K>, target: &mut [u8], window: &Rect, clip: &Rect) {
    let part = layer.rect.intersection(clip);
    if part.is_empty() {
        return;
    }
    let bytes = part.width as usize * 4;
    let at = |rect: &Rect, row: u32| {
        ((row - rect.y) as usize * rect.width as usize + (part.x - rect.x) as usize) * 4
    };
    for row in part.y..part.bottom() {
        let (to, from) = (at(window, row), at(&layer.rect, row));
        over(
            &mut target[to..to + bytes],
            &layer.pixels[from..from + bytes],
        );
    }
}

/// `pixels` of `rect` onto a whole frame, `down` pixels lower.
pub(super) fn shifted(
    target: &mut [u8],
    (width, height): (u32, u32),
    rect: Rect,
    pixels: &[u8],
    down: u32,
) {
    let row = rect.width as usize * 4;
    let rows = (rect.y + down..height).zip(pixels.chunks_exact(row));
    for (y, line) in rows {
        let at = (y * width + rect.x) as usize * 4;
        over(&mut target[at..at + row], line);
    }
}
/// Scales premultiplied pixels to `level` of 255.
pub(super) fn dim(pixels: &mut [u8], level: u32) {
    for value in pixels {
        *value = ((u32::from(*value) * level + 127) / 255) as u8;
    }
}

/// Premultiplied source-over.
pub(super) fn over(below: &mut [u8], above: &[u8]) {
    for (below, above) in below.chunks_exact_mut(4).zip(above.chunks_exact(4)) {
        match above[3] {
            0 => {}
            255 => below.copy_from_slice(above),
            alpha => {
                let keep = 255 - u32::from(alpha);
                for (b, a) in below.iter_mut().zip(above) {
                    *b = (u32::from(*a) + (u32::from(*b) * keep + 127) / 255).min(255) as u8;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    const FRAME: (u32, u32) = (64, 32);
    fn solid(key: u8, x: u32, y: u32, width: u32, height: u32, alpha: u8) -> Option<Layer<u8>> {
        let rect = Rect {
            x,
            y,
            width,
            height,
        };
        let value = (u32::from(key) * u32::from(alpha) / 255) as u8;
        Some(Layer {
            key,
            rect,
            pixels: Arc::new([value, value, value, alpha].repeat(rect.area() as usize)),
            panel: None,
        })
    }
    /// Composing everything from nothing is the reference for every repair.
    fn reference(slots: &[Option<Layer<u8>>]) -> Vec<u8> {
        let mut all = Layers::new(FRAME, slots.len());
        all.replace(slots.to_vec());
        all.rgba
    }

    #[test]
    fn rectangles_grow_to_whole_chroma_samples_and_stay_in_the_frame() {
        let rect = Rect::around([3.2, 5.9, 10.1, 7.], FRAME);
        assert_eq!((rect.x, rect.y, rect.width, rect.height), (2, 4, 12, 10));
        let edge = Rect::around([60.5, 30.5, 40., 40.], FRAME);
        assert_eq!((edge.x, edge.y, edge.width, edge.height), (60, 30, 4, 2));
        assert!(Rect::around([70., 0., 5., 5.], FRAME).is_empty());
        assert!(Rect::around([-9., 0., 5., 5.], FRAME).is_empty());
    }

    #[test]
    fn overlapping_rectangles_merge_until_none_is_blended_twice() {
        let at = |x, width| Rect {
            x,
            y: 0,
            width,
            height: 4,
        };
        assert_eq!(disjoint([at(0, 4), at(10, 4)]).len(), 2);
        // The third joins both, and their union must not leave an overlap.
        assert_eq!(disjoint([at(0, 4), at(10, 4), at(2, 10)]), [at(0, 14)]);
        assert_eq!(disjoint([at(0, 4), Rect::default()]), [at(0, 4)]);
        let many = (0..12).map(|n| at(n * 4, 2));
        assert_eq!(disjoint(many), [at(0, 46)]);
    }

    #[test]
    fn far_apart_layers_update_alone_and_an_expired_one_leaves_nothing() {
        let mut layers = Layers::new(FRAME, 3);
        let corner = solid(200, 0, 0, 8, 4, 128);
        let side = solid(90, 48, 16, 12, 8, 210);
        let first = layers.replace(vec![None, corner.clone(), side.clone()]);
        assert_eq!(first.iter().map(Rect::area).sum::<u64>(), 32 + 96);
        assert_eq!(layers.visible(), first);
        // A changed value repaints its own card only.
        let changed = solid(91, 48, 16, 12, 8, 210);
        let slots = vec![None, corner.clone(), changed.clone()];
        let damage = layers.replace(slots.clone());
        assert_eq!(damage, [side.as_ref().unwrap().rect]);
        assert_eq!(layers.rgba, reference(&slots));
        // Nothing changed: nothing to do.
        assert!(layers.replace(slots).is_empty());
        // The corner toast expires; the card stays untouched.
        let slots = vec![None, None, changed];
        assert_eq!(layers.replace(slots.clone()), [corner.unwrap().rect]);
        assert_eq!(layers.rgba, reference(&slots));
        assert!(layers.rgba[..32].iter().all(|v| *v == 0), "no residue");
    }

    #[test]
    fn a_moved_layer_reuses_its_pixels_and_uncovers_what_was_below() {
        let mut layers = Layers::new(FRAME, 2);
        let below = solid(40, 0, 0, 64, 32, 255);
        let mut above = solid(250, 4, 4, 8, 8, 100).unwrap();
        layers.replace(vec![below.clone(), Some(above.clone())]);
        above.rect.x = 40;
        let slots = vec![below.clone(), Some(above.clone())];
        let damage = layers.replace(slots.clone());
        assert_eq!(damage.iter().map(Rect::area).sum::<u64>(), 128);
        assert_eq!(layers.rgba, reference(&slots));
        assert!(layers.cached(1, &250).is_some());
        assert!(layers.cached(1, &1).is_none());
        // An overlapping full-frame card makes one region, not two.
        assert_eq!(layers.visible().len(), 1);
    }
}
