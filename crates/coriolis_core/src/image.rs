//! Images held in main memory, before they reach the GPU.

/// Number of bytes of one pixel: red, green, blue, alpha.
pub const BYTES_PER_PIXEL: usize = 4;

/// One pixel as red, green, blue and alpha, each from 0 to 255, in sRGB.
pub type Rgba8 = [u8; BYTES_PER_PIXEL];

/// Width and height of the texture shown on meshes that have none.
const MISSING_TEXTURE_SIZE: u32 = 256;

/// Number of squares along each side of the missing-texture checkerboard.
const MISSING_TEXTURE_SQUARES: u32 = 8;

/// Bright colour of the missing-texture checkerboard.
const MISSING_TEXTURE_BRIGHT: Rgba8 = [255, 0, 255, 255];

/// Dark colour of the missing-texture checkerboard.
const MISSING_TEXTURE_DARK: Rgba8 = [0, 0, 0, 255];

/// A rectangle of sRGB pixels, stored row by row from the top.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Image {
    width: u32,
    height: u32,
    pixels: Vec<u8>,
}

impl Image {
    /// Builds an image by asking for the colour of each pixel.
    ///
    /// `color_at` receives the column and the row of the pixel, counted from
    /// the top-left corner.
    #[must_use]
    pub fn from_fn(width: u32, height: u32, color_at: impl Fn(u32, u32) -> Rgba8) -> Self {
        let pixels = (0..height)
            .flat_map(|y| (0..width).map(move |x| (x, y)))
            .flat_map(|(x, y)| color_at(x, y))
            .collect();
        Self {
            width,
            height,
            pixels,
        }
    }

    /// Builds an image from its pixel bytes, [`BYTES_PER_PIXEL`] per pixel,
    /// row by row from the top.
    ///
    /// # Errors
    ///
    /// Fails when the image has no pixel or when `pixels` does not hold
    /// exactly what `width` and `height` call for.
    pub fn from_pixels(width: u32, height: u32, pixels: Vec<u8>) -> Result<Self, InvalidImage> {
        let expected = usize::try_from(width)
            .ok()
            .zip(usize::try_from(height).ok())
            .and_then(|(width, height)| width.checked_mul(height)?.checked_mul(BYTES_PER_PIXEL));
        if width == 0 || height == 0 || expected != Some(pixels.len()) {
            return Err(InvalidImage);
        }
        Ok(Self {
            width,
            height,
            pixels,
        })
    }

    /// An image of one colour.
    #[must_use]
    pub fn plain(width: u32, height: u32, color: Rgba8) -> Self {
        Self::from_fn(width, height, |_, _| color)
    }

    /// The texture drawn on any mesh that has no texture of its own.
    ///
    /// It is deliberately loud, so that a forgotten texture cannot be mistaken
    /// for an intended look.
    #[must_use]
    pub fn missing_texture() -> Self {
        let square_size = MISSING_TEXTURE_SIZE / MISSING_TEXTURE_SQUARES;
        Self::from_fn(MISSING_TEXTURE_SIZE, MISSING_TEXTURE_SIZE, |x, y| {
            if (x / square_size + y / square_size).is_multiple_of(2) {
                MISSING_TEXTURE_BRIGHT
            } else {
                MISSING_TEXTURE_DARK
            }
        })
    }

    /// Number of pixels in a row.
    #[must_use]
    pub fn width(&self) -> u32 {
        self.width
    }

    /// Number of rows.
    #[must_use]
    pub fn height(&self) -> u32 {
        self.height
    }

    /// Pixel bytes, [`BYTES_PER_PIXEL`] per pixel, row by row from the top.
    #[must_use]
    pub fn pixels(&self) -> &[u8] {
        &self.pixels
    }
}

/// Pixel bytes that do not make an image of the size they are given for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("the pixels do not make an image of the given size")]
pub struct InvalidImage;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pixels_make_an_image_only_at_the_right_size() {
        let image = Image::from_pixels(2, 1, vec![0; 2 * BYTES_PER_PIXEL]).unwrap();
        assert_eq!(image, Image::plain(2, 1, [0; BYTES_PER_PIXEL]));
        assert_eq!(
            Image::from_pixels(2, 2, vec![0; 2 * BYTES_PER_PIXEL]),
            Err(InvalidImage)
        );
        assert_eq!(Image::from_pixels(0, 1, Vec::new()), Err(InvalidImage));
    }

    const RED: Rgba8 = [255, 0, 0, 255];
    const BLUE: Rgba8 = [0, 0, 255, 255];

    #[test]
    fn pixels_are_stored_row_by_row() {
        let image = Image::from_fn(2, 3, |x, _| if x == 0 { RED } else { BLUE });
        assert_eq!(image.width(), 2);
        assert_eq!(image.height(), 3);
        assert_eq!(image.pixels().len(), 2 * 3 * BYTES_PER_PIXEL);
        assert_eq!(image.pixels()[..BYTES_PER_PIXEL], RED);
        assert_eq!(image.pixels()[BYTES_PER_PIXEL..2 * BYTES_PER_PIXEL], BLUE);
    }

    #[test]
    fn missing_texture_alternates_two_colours() {
        let image = Image::missing_texture();
        let square_bytes = usize::try_from(MISSING_TEXTURE_SIZE / MISSING_TEXTURE_SQUARES).unwrap()
            * BYTES_PER_PIXEL;
        assert_eq!(image.pixels()[..BYTES_PER_PIXEL], MISSING_TEXTURE_BRIGHT);
        assert_eq!(
            image.pixels()[square_bytes..square_bytes + BYTES_PER_PIXEL],
            MISSING_TEXTURE_DARK
        );
    }
}
