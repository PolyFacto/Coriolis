//! Grid texture that makes the scale of untextured sample scenes readable.

use coriolis_core::image::{Image, Rgba8};

/// Pixels along one metre of the grid; the texture covers one square metre.
const PIXELS_PER_METRE: u32 = 512;

/// Half the width of the lines drawn every metre, in metres.
const METRE_LINE_HALF_WIDTH: f32 = 0.01;

/// Half the width of the lines drawn every half metre, in metres.
const HALF_METRE_LINE_HALF_WIDTH: f32 = 0.004;

/// Position of the half-metre line within a metre.
const HALF_METRE: f32 = 0.5;

/// Colour of the surface between lines.
const SURFACE_COLOR: Rgba8 = [150, 150, 150, 255];

/// Colour of the lines drawn every half metre.
const HALF_METRE_LINE_COLOR: Rgba8 = [120, 120, 120, 255];

/// Colour of the lines drawn every metre.
const METRE_LINE_COLOR: Rgba8 = [60, 60, 60, 255];

/// Distance in metres from a pixel centre to the nearest metre line and to the
/// half-metre line, along one axis.
fn line_distances(pixel: u32) -> (f32, f32) {
    let position = (f64::from(pixel) + 0.5) / f64::from(PIXELS_PER_METRE);
    #[expect(
        clippy::cast_possible_truncation,
        reason = "a position within one metre is exact enough in single precision"
    )]
    let position = position as f32;
    (position.min(1.0 - position), (position - HALF_METRE).abs())
}

/// Grey texture covering one square metre, with a line every metre and a
/// fainter one every half metre.
#[must_use]
pub fn prototype_grid_texture() -> Image {
    Image::from_fn(PIXELS_PER_METRE, PIXELS_PER_METRE, |x, y| {
        let (x_metre, x_half) = line_distances(x);
        let (y_metre, y_half) = line_distances(y);
        if x_metre.min(y_metre) < METRE_LINE_HALF_WIDTH {
            METRE_LINE_COLOR
        } else if x_half.min(y_half) < HALF_METRE_LINE_HALF_WIDTH {
            HALF_METRE_LINE_COLOR
        } else {
            SURFACE_COLOR
        }
    })
}

#[cfg(test)]
mod tests {
    use coriolis_core::image::BYTES_PER_PIXEL;

    use super::*;

    fn pixel(image: &Image, x: u32, y: u32) -> &[u8] {
        let index = usize::try_from(y * image.width() + x).unwrap() * BYTES_PER_PIXEL;
        &image.pixels()[index..index + BYTES_PER_PIXEL]
    }

    #[test]
    fn the_texture_covers_one_square_metre() {
        let image = prototype_grid_texture();
        assert_eq!(image.width(), PIXELS_PER_METRE);
        assert_eq!(image.height(), PIXELS_PER_METRE);
    }

    #[test]
    fn lines_sit_on_the_metre_and_the_half_metre() {
        let image = prototype_grid_texture();
        let half = PIXELS_PER_METRE / 2;
        let quarter = PIXELS_PER_METRE / 4;
        assert_eq!(pixel(&image, 0, quarter), METRE_LINE_COLOR);
        assert_eq!(
            pixel(&image, PIXELS_PER_METRE - 1, quarter),
            METRE_LINE_COLOR
        );
        assert_eq!(pixel(&image, quarter, 0), METRE_LINE_COLOR);
        assert_eq!(pixel(&image, half, quarter), HALF_METRE_LINE_COLOR);
        assert_eq!(pixel(&image, quarter, half), HALF_METRE_LINE_COLOR);
        assert_eq!(pixel(&image, quarter, quarter), SURFACE_COLOR);
    }
}
