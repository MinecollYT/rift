//! The remote desktop as the session decoded it, shared with the view. The
//! session writes under the lock while it decodes; the view copies the
//! changed tiles out (see `ui::rdp_view`).
//!
//! The view keeps the desktop as square tiles of [`TILE`] pixels, one texture
//! each, so a blinking cursor uploads one tile and not the whole picture.

use std::sync::{Arc, Mutex, MutexGuard};

use ironrdp_graphics::image_processing::PixelFormat;
use ironrdp_session::image::DecodedImage;

/// Pixel layout of the frame: what GPUI's `RenderImage` takes.
pub const FORMAT: PixelFormat = PixelFormat::BgrA32;

/// A changed area, in desktop pixels, end exclusive.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rect {
    pub x: u16,
    pub y: u16,
    pub right: u16,
    pub bottom: u16,
}

/// The desktop and what changed on it.
pub struct Frame {
    /// The picture IronRDP decodes into, in [`FORMAT`].
    pub image: DecodedImage,
    /// Changed since the view last looked.
    pub dirty: Vec<Rect>,
    /// Bumped when the desktop size changes: the view drops what it has.
    pub generation: u64,
}

impl Frame {
    pub fn width(&self) -> u16 {
        self.image.width()
    }

    pub fn height(&self) -> u16 {
        self.image.height()
    }

    /// A new, black desktop of this size.
    pub fn reset(&mut self, width: u16, height: u16) {
        self.image = DecodedImage::new(FORMAT, width, height);
        self.dirty.clear();
        self.generation += 1;
    }

    /// Records `rect` (inclusive bounds, as IronRDP reports them).
    pub fn mark(&mut self, left: u16, top: u16, right: u16, bottom: u16) {
        let r = Rect {
            x: left.min(self.width()),
            y: top.min(self.height()),
            right: right.saturating_add(1).min(self.width()),
            bottom: bottom.saturating_add(1).min(self.height()),
        };
        if r.x < r.right && r.y < r.bottom {
            // A hidden tab is not painted: past this many, redo it all.
            if self.dirty.len() >= MAX_DIRTY {
                self.dirty.clear();
                self.dirty.push(self.full());
            } else {
                self.dirty.push(r);
            }
        }
    }

    /// The whole desktop.
    pub fn full(&self) -> Rect {
        Rect {
            x: 0,
            y: 0,
            right: self.width(),
            bottom: self.height(),
        }
    }
}

/// Changed areas kept before they are replaced by one for the whole desktop.
const MAX_DIRTY: usize = 256;

/// The frame as session and view share it.
pub type SharedFrame = Arc<Mutex<Frame>>;

/// A frame of one black pixel; `reset` gives it the real size after the login.
pub fn new_shared() -> SharedFrame {
    Arc::new(Mutex::new(Frame {
        image: DecodedImage::new(FORMAT, 1, 1),
        dirty: Vec::new(),
        generation: 0,
    }))
}

/// Locks the frame. Hold it only briefly: the session cannot decode meanwhile.
/// After a panic in another thread the frame is used as it is; the worst that
/// can be wrong with it are some pixels.
pub fn lock(frame: &SharedFrame) -> MutexGuard<'_, Frame> {
    frame.lock().unwrap_or_else(|e| e.into_inner())
}

/// Side of a square tile the view uploads as one texture.
pub const TILE: u16 = 256;

/// Tiles (column, row) that `r` touches.
pub fn tiles_of(r: Rect) -> impl Iterator<Item = (u16, u16)> {
    let (c0, c1) = (r.x / TILE, (r.right.max(1) - 1) / TILE);
    let (r0, r1) = (r.y / TILE, (r.bottom.max(1) - 1) / TILE);
    (r0..=r1).flat_map(move |row| (c0..=c1).map(move |col| (col, row)))
}

/// Copies tile (`col`, `row`) of a `width` x `height` BGRA picture with
/// `stride` bytes per row out of `data`, alpha forced opaque (decoders
/// leave it 0). Returns the tile's size and pixels.
pub fn copy_tile(
    data: &[u8],
    stride: usize,
    width: u16,
    height: u16,
    col: u16,
    row: u16,
) -> (u32, u32, Vec<u8>) {
    let x0 = usize::from(col) * usize::from(TILE);
    let y0 = usize::from(row) * usize::from(TILE);
    let w = (usize::from(width).saturating_sub(x0)).min(usize::from(TILE));
    let h = (usize::from(height).saturating_sub(y0)).min(usize::from(TILE));
    let mut out = Vec::with_capacity(w * h * 4);
    for y in y0..y0 + h {
        let start = y * stride + x0 * 4;
        let Some(line) = data.get(start..start + w * 4) else {
            break;
        };
        out.extend_from_slice(line);
    }
    for px in out.as_chunks_mut::<4>().0 {
        px[3] = 0xFF;
    }
    (w as u32, h as u32, out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tiles_cover_the_rect() {
        let r = Rect {
            x: 250,
            y: 0,
            right: 260,
            bottom: 1,
        };
        assert_eq!(tiles_of(r).collect::<Vec<_>>(), [(0, 0), (1, 0)]);
        let r = Rect {
            x: 0,
            y: 255,
            right: 256,
            bottom: 257,
        };
        assert_eq!(tiles_of(r).collect::<Vec<_>>(), [(0, 0), (0, 1)]);
    }

    #[test]
    fn tile_copy_clips_and_sets_alpha() {
        // 300 x 2 picture, every byte 7: tile (1, 0) is 44 x 2.
        let (w, h, stride) = (300u16, 2u16, 300 * 4);
        let data = vec![7u8; stride * usize::from(h)];
        let (tw, th, px) = copy_tile(&data, stride, w, h, 1, 0);
        assert_eq!((tw, th), (44, 2));
        assert_eq!(px.len(), 44 * 2 * 4);
        assert_eq!(&px[..4], &[7, 7, 7, 0xFF]);
    }

    #[test]
    fn mark_clamps_to_the_desktop() {
        let mut f = Frame {
            image: DecodedImage::new(FORMAT, 100, 50),
            dirty: Vec::new(),
            generation: 0,
        };
        f.mark(90, 40, 200, 200);
        assert_eq!(
            f.dirty,
            [Rect {
                x: 90,
                y: 40,
                right: 100,
                bottom: 50
            }]
        );
        f.dirty.clear();
        f.mark(150, 0, 160, 10);
        assert!(f.dirty.is_empty());
        // Too many small updates collapse into one full one.
        for _ in 0..MAX_DIRTY + 1 {
            f.mark(0, 0, 0, 0);
        }
        assert!(f.dirty.len() <= MAX_DIRTY);
        assert!(f.dirty.contains(&f.full()));
    }
}
