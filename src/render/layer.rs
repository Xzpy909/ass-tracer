//! The parts of a picture, for those who paint it themselves.

use std::sync::Arc;

use super::Rect;
use super::paint;
use crate::color::Rgb;
use crate::raster;

/// A part of a picture that has one colour.
///
/// To paint it, go through all pixels of `area` and mix the colour into each
/// of them, as much as the mask and `opacity` together say.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct Layer {
    /// The pixels of the picture that it covers.
    pub area: Rect,
    /// The colour, which is not premultiplied.
    pub color: Rgb,
    /// How opaque the colour is, up to 255.
    pub opacity: u8,
    /// How much of each pixel is covered. The mask can be larger than the
    /// area.
    pub mask: Mask,
    /// The column of the mask that belongs to the left edge of the area.
    pub mask_x: u32,
    /// The row of the mask that belongs to the upper edge of the area.
    pub mask_y: u32,
}

/// How much of each pixel is covered. Copies share their memory.
#[derive(Clone, Debug)]
pub struct Mask(Arc<raster::Mask>);

impl Mask {
    /// Width in pixels.
    pub fn width(&self) -> u32 {
        self.0.area.width() as u32
    }

    /// Height in pixels.
    pub fn height(&self) -> u32 {
        self.0.area.height() as u32
    }

    /// One number for each pixel, row by row from the top. 255 is completely
    /// covered.
    pub fn data(&self) -> &[u8] {
        &self.0.data
    }

    /// A number that belongs to this mask only, as long as the program runs.
    /// Those who copy masks to somewhere else, such as a graphics card, know
    /// by it which ones they already have.
    pub fn id(&self) -> u64 {
        self.0.number()
    }
}

/// Masks are equal if they cover the same.
impl PartialEq for Mask {
    fn eq(&self, other: &Self) -> bool {
        paint::is_same(&self.0, &other.0)
    }
}

impl Layer {
    pub(super) fn new(layer: &paint::Layer) -> Self {
        let area = layer.area;
        let (mask, start) = layer.clipped();
        Self {
            area: area.into(),
            color: layer.color,
            opacity: layer.opacity,
            mask_x: (area.x0 - start.0 - mask.area.x0) as u32,
            mask_y: (area.y0 - start.1 - mask.area.y0) as u32,
            mask: Mask(mask),
        }
    }
}
