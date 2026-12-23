//! Independent overlay layers: the request toast, each operation card, the
//! pause mark, and a full-frame card on its backdrop. A layer keeps its pixels until its own
//! content changes, so moving, hiding or replacing one never redraws the
//! others. The composed image is repaired only where something changed, and
//! the encoder path learns which rectangles to convert and which to blend.

/// Pixels at even positions and sizes: one chroma sample covers 2x2 of them.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Rect {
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
    fn right(&self) -> u32 {
        self.x + self.width
    }
    fn bottom(&self) -> u32 {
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
    fn union(&self, other: &Self) -> Self {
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
pub(crate) const MAX_RECTS: usize = 8;

/// Covers `rects` without overlap: a pixel must never be blended twice.
pub(crate) fn disjoint(rects: impl IntoIterator<Item = Rect>) -> Vec<Rect> {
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

/// One layer's own premultiplied RGBA, `rect.width * rect.height` pixels.
#[derive(Clone)]
pub(crate) struct Layer<K> {
    /// Everything its pixels depend on, without the position.
    pub key: K,
    pub rect: Rect,
    pub pixels: std::sync::Arc<Vec<u8>>,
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

    /// Draws the layers from slot `first` up onto `target`, an image of
    /// exactly `window`, the way the composed image has them.
    pub fn cover(&self, target: &mut [u8], window: Rect, first: usize) {
        self.part(target, window, first..self.slots.len());
    }

    /// Whether `cover` would draw anything.
    pub fn covers(&self, window: Rect, first: usize) -> bool {
        (self.slots[first..].iter().flatten())
            .any(|layer| !layer.rect.intersection(&window).is_empty())
    }

    /// Like `cover`, for the layers in `slots`.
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
