//! Reading PNG files into images, and writing images as PNG files.

use std::io::Cursor;

use coriolis_core::image::{BYTES_PER_PIXEL, Image};
use png::{BitDepth, ColorType, Decoder, Encoder, Limits, Transformations};
use thiserror::Error;

/// Most texels along a side of a texture, as `docs/domains/rendering.md`
/// decides.
pub const MAX_TEXTURE_SIDE: u32 = 4096;

/// The first bytes of every PNG file.
const PNG_SIGNATURE: [u8; 8] = [0x89, b'P', b'N', b'G', b'\r', b'\n', 0x1a, b'\n'];

/// Most memory the decoder may set aside besides the pixels it returns, in
/// bytes: several times what the largest accepted texture needs.
const DECODER_MEMORY_LIMIT: usize = 256 * 1024 * 1024;

/// The alpha of a pixel of an image that has none: opaque.
const OPAQUE: u8 = u8::MAX;

/// Reason some bytes cannot be used as a texture.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum TextureError {
    /// The bytes are not a PNG file.
    #[error("it is not a PNG file, the only texture format read for now")]
    NotPng,
    /// The image is larger than textures may be.
    #[error(
        "it is {width} by {height} texels, more than the {MAX_TEXTURE_SIDE} a texture may have \
         along a side"
    )]
    TooLarge {
        /// Its width, in texels.
        width: u32,
        /// Its height, in texels.
        height: u32,
    },
    /// The PNG file is cut short or damaged.
    #[error("the PNG file is damaged: {0}")]
    Damaged(String),
}

impl From<png::DecodingError> for TextureError {
    fn from(error: png::DecodingError) -> Self {
        Self::Damaged(error.to_string())
    }
}

/// An image could not be written as a PNG file.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[error("the image could not be written as a PNG file: {0}")]
pub struct PngEncodingError(String);

impl From<png::EncodingError> for PngEncodingError {
    fn from(error: png::EncodingError) -> Self {
        Self(error.to_string())
    }
}

/// Encodes an image as a PNG file of four 8-bit channels, without loss:
/// [`decode_png`] reads back the same pixels.
///
/// # Errors
///
/// Fails when the encoder refuses the image.
pub fn encode_png(image: &Image) -> Result<Vec<u8>, PngEncodingError> {
    let mut bytes = Vec::new();
    let mut encoder = Encoder::new(&mut bytes, image.width(), image.height());
    encoder.set_color(ColorType::Rgba);
    encoder.set_depth(BitDepth::Eight);
    let mut writer = encoder.write_header()?;
    writer.write_image_data(image.pixels())?;
    writer.finish()?;
    Ok(bytes)
}

/// Decodes a PNG file into an image of four 8-bit channels.
///
/// # Errors
///
/// Fails when the bytes are not a PNG file, when the image is larger than
/// [`MAX_TEXTURE_SIDE`] along a side, or when the file is damaged.
pub fn decode_png(bytes: &[u8]) -> Result<Image, TextureError> {
    if !bytes.starts_with(&PNG_SIGNATURE) {
        return Err(TextureError::NotPng);
    }
    let mut decoder = Decoder::new_with_limits(
        Cursor::new(bytes),
        Limits {
            bytes: DECODER_MEMORY_LIMIT,
        },
    );
    // Palettes and low bit depths become plain 8-bit channels.
    decoder.set_transformations(Transformations::EXPAND | Transformations::STRIP_16);
    let header = decoder.read_header_info()?;
    let (width, height) = (header.width, header.height);
    if width > MAX_TEXTURE_SIDE || height > MAX_TEXTURE_SIDE {
        return Err(TextureError::TooLarge { width, height });
    }
    let mut reader = decoder.read_info()?;
    let size = reader
        .output_buffer_size()
        .ok_or_else(|| TextureError::Damaged("its size cannot be told".to_owned()))?;
    let mut unpacked = vec![0; size];
    let frame = reader.next_frame(&mut unpacked)?;
    unpacked.truncate(frame.buffer_size());
    if frame.bit_depth != BitDepth::Eight {
        return Err(TextureError::Damaged(
            "its channels could not be brought to 8 bits".to_owned(),
        ));
    }
    let pixels: Vec<u8> = match frame.color_type {
        ColorType::Rgba => unpacked,
        ColorType::Rgb => unpacked
            .chunks_exact(3)
            .flat_map(|pixel| [pixel[0], pixel[1], pixel[2], OPAQUE])
            .collect(),
        ColorType::GrayscaleAlpha => unpacked
            .chunks_exact(2)
            .flat_map(|pixel| [pixel[0], pixel[0], pixel[0], pixel[1]])
            .collect(),
        ColorType::Grayscale => unpacked
            .iter()
            .flat_map(|value| [*value, *value, *value, OPAQUE])
            .collect(),
        ColorType::Indexed => {
            return Err(TextureError::Damaged(
                "its palette could not be turned into colours".to_owned(),
            ));
        }
    };
    debug_assert!(pixels.len().is_multiple_of(BYTES_PER_PIXEL));
    Image::from_pixels(frame.width, frame.height, pixels)
        .map_err(|error| TextureError::Damaged(error.to_string()))
}
