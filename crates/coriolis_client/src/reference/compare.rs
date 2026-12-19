//! Comparing a picture with its reference, pixel by pixel.

use coriolis_core::image::{BYTES_PER_PIXEL, Image, Rgba8};
use thiserror::Error;

use super::views::Thresholds;

/// Colour of a changed pixel in the picture of the differences: a bright
/// magenta, seen at once over the dimmed grey picture around it.
const CHANGED: Rgba8 = [u8::MAX, 0, u8::MAX, u8::MAX];

/// Number of colour channels averaged into the grey of an unchanged pixel.
const COLOUR_CHANNELS: u16 = 3;

/// What the grey of an unchanged pixel is divided by, so that the changed
/// ones stand out.
const DIMMING: u16 = 3;

/// A picture and its reference do not have the same size.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
#[error(
    "the reference is {} by {} pixels and the new picture {} by {}",
    reference.0,
    reference.1,
    new.0,
    new.1
)]
pub(crate) struct SizeMismatch {
    /// Width and height of the reference.
    pub(crate) reference: (u32, u32),
    /// Width and height of the new picture.
    pub(crate) new: (u32, u32),
}

/// Which pixels of a picture changed from its reference.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Comparison {
    /// For each pixel, row by row from the top, whether one of its channels
    /// changed by more than the threshold of a channel.
    changed: Vec<bool>,
}

impl Comparison {
    /// Compares `new` with `reference`: a pixel changed when one of its
    /// channels moved by more than `channel_threshold`.
    pub(crate) fn new(
        reference: &Image,
        new: &Image,
        channel_threshold: u8,
    ) -> Result<Self, SizeMismatch> {
        let size = |image: &Image| (image.width(), image.height());
        if size(reference) != size(new) {
            return Err(SizeMismatch {
                reference: size(reference),
                new: size(new),
            });
        }
        let changed = reference
            .pixels()
            .chunks_exact(BYTES_PER_PIXEL)
            .zip(new.pixels().chunks_exact(BYTES_PER_PIXEL))
            .map(|(before, after)| {
                before
                    .iter()
                    .zip(after)
                    .any(|(before, after)| before.abs_diff(*after) > channel_threshold)
            })
            .collect();
        Ok(Self { changed })
    }

    /// Number of pixels that changed.
    pub(crate) fn changed_count(&self) -> u64 {
        self.changed.iter().map(|changed| u64::from(*changed)).sum()
    }

    /// Whether the view changed: more of its pixels changed than
    /// `thresholds` let pass.
    pub(crate) fn differs(&self, thresholds: Thresholds) -> bool {
        self.changed_count() > thresholds.pixels
    }

    /// The picture of the differences: `new`, the picture this comparison
    /// was made with, dimmed and in grey, with each changed pixel in a
    /// bright colour.
    pub(crate) fn difference_image(&self, new: &Image) -> Image {
        let width = usize::try_from(new.width()).unwrap_or(usize::MAX);
        Image::from_fn(new.width(), new.height(), |x, y| {
            let place = usize::try_from(y)
                .unwrap_or(usize::MAX)
                .saturating_mul(width)
                .saturating_add(usize::try_from(x).unwrap_or(usize::MAX));
            if self.changed.get(place).copied().unwrap_or(false) {
                return CHANGED;
            }
            let start = place.saturating_mul(BYTES_PER_PIXEL);
            let sum: u16 = new
                .pixels()
                .iter()
                .skip(start)
                .take(usize::from(COLOUR_CHANNELS))
                .map(|channel| u16::from(*channel))
                .sum();
            let grey = u8::try_from(sum / (COLOUR_CHANNELS * DIMMING)).unwrap_or(u8::MAX);
            [grey, grey, grey, u8::MAX]
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const GREY: Rgba8 = [120, 120, 120, 255];

    fn picture() -> Image {
        Image::from_fn(4, 3, |x, y| {
            let shade = u8::try_from(x * 40 + y * 10).unwrap();
            [shade, shade, shade, 255]
        })
    }

    /// `picture` with the pixels at `places` given another colour, each
    /// channel moved by `by`.
    fn changed(places: &[(u32, u32)], by: u8) -> Image {
        let original = picture();
        Image::from_fn(4, 3, |x, y| {
            let at = usize::try_from((y * 4 + x) * 4).unwrap();
            let pixel: Rgba8 = original.pixels()[at..at + 4].try_into().unwrap();
            if places.contains(&(x, y)) {
                [pixel[0] + by, pixel[1], pixel[2], pixel[3]]
            } else {
                pixel
            }
        })
    }

    #[test]
    fn identical_pictures_do_not_differ() {
        let comparison = Comparison::new(&picture(), &picture(), 0).unwrap();
        assert_eq!(comparison.changed_count(), 0);
        assert!(!comparison.differs(Thresholds::default()));
    }

    #[test]
    fn one_pixel_changed_by_one_differs_without_tolerance() {
        let comparison = Comparison::new(&picture(), &changed(&[(2, 1)], 1), 0).unwrap();
        assert_eq!(comparison.changed_count(), 1);
        assert!(comparison.differs(Thresholds::default()));
    }

    #[test]
    fn loosened_thresholds_let_smaller_changes_pass_and_no_more() {
        let thresholds = Thresholds {
            channel: 8,
            pixels: 2,
        };
        let faint = Comparison::new(&picture(), &changed(&[(0, 0), (1, 1), (2, 2)], 8), 8).unwrap();
        assert_eq!(faint.changed_count(), 0);
        let two = Comparison::new(&picture(), &changed(&[(0, 0), (1, 1)], 9), 8).unwrap();
        assert!(!two.differs(thresholds));
        let three = Comparison::new(&picture(), &changed(&[(0, 0), (1, 1), (2, 2)], 9), 8).unwrap();
        assert!(three.differs(thresholds));
    }

    #[test]
    fn pictures_of_different_sizes_are_an_error_that_says_so() {
        let small = Image::plain(2, 3, GREY);
        let error = Comparison::new(&picture(), &small, 0).unwrap_err();
        assert_eq!(
            error,
            SizeMismatch {
                reference: (4, 3),
                new: (2, 3),
            }
        );
        assert_eq!(
            error.to_string(),
            "the reference is 4 by 3 pixels and the new picture 2 by 3"
        );
    }

    #[test]
    fn the_picture_of_differences_marks_exactly_the_changed_pixels() {
        let places = [(0, 2), (3, 0)];
        let new = changed(&places, 50);
        let difference = Comparison::new(&picture(), &new, 0)
            .unwrap()
            .difference_image(&new);
        assert_eq!((difference.width(), difference.height()), (4, 3));
        for (place, pixel) in difference.pixels().chunks_exact(4).enumerate() {
            let place = u32::try_from(place).unwrap();
            let is_changed = places.contains(&(place % 4, place / 4));
            assert_eq!(pixel == CHANGED, is_changed, "{place}");
            if !is_changed {
                // Dimmed grey, never the colour of a change.
                assert_eq!(pixel[0], pixel[1]);
                assert!(pixel[0] < u8::MAX / 2);
            }
        }
    }
}
