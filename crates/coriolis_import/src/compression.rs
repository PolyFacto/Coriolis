//! Compressing textures for the graphics card, at import.
//!
//! Each texture is compressed in the format that suits what it holds, as
//! Unreal's Compression Settings: colours and packed values in BC7, normal
//! maps in BC5, which keeps their first two components and lets the shaders
//! work out the third, height maps in BC4, which keeps one. A compressed
//! texture takes a quarter of the memory of the decoded one, an eighth in
//! BC4.
//!
//! BC7 is made twice: fast, to show a new texture at once, then at high
//! quality, which replaces it. BC5 and BC4 have a single quality and cost
//! next to nothing.

use std::num::NonZeroUsize;
use std::thread;

use coriolis_core::content::Compression;
use coriolis_core::encoded_texture::{
    BLOCK_SIDE, EncodedTexture, InvalidEncodedTexture, TextureEncoding,
};
use coriolis_core::image::{BYTES_PER_PIXEL, Image};
use coriolis_core::texture::{MipChain, TextureRole};
use intel_tex_2::{RSurface, RgSurface, RgbaSurface, bc4, bc5, bc7};

/// Bytes of one block of BC5 or BC7.
const BLOCK_BYTES: usize = 16;

/// Bytes of one block of BC4.
const SINGLE_CHANNEL_BLOCK_BYTES: usize = 8;

/// Bytes of a texel handed to the BC4 compressor: red.
const RED_BYTES: usize = 1;

/// Bytes of a texel handed to the BC5 compressor: red and green.
const RED_GREEN_BYTES: usize = 2;

/// Position of alpha in a texel.
const ALPHA: usize = 3;

/// Alpha of a texel that hides nothing behind it.
const OPAQUE: u8 = u8::MAX;

/// How carefully a texture is compressed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CompressionQuality {
    /// Quick enough to show a texture at once after an export: about 0.1 s
    /// for a texture of 2048 by 2048 on the owner's PC.
    Fast,
    /// What is kept: about 0.4 s for a texture of 2048 by 2048 on the
    /// owner's PC, four times longer than `Fast` for a picture closer to
    /// the source.
    High,
}

impl CompressionQuality {
    /// Both qualities, the one shown first first.
    pub const ALL: [Self; 2] = [Self::Fast, Self::High];
}

/// The encoding of a texture of `role` that its material file asks to be
/// compressed or not.
#[must_use]
pub fn encoding_for(role: TextureRole, compression: Compression) -> TextureEncoding {
    match (compression, role) {
        (Compression::Uncompressed, _) => TextureEncoding::Rgba8,
        (Compression::Automatic, TextureRole::Normal) => TextureEncoding::Bc5,
        (Compression::Automatic, TextureRole::Height) => TextureEncoding::Bc4,
        (
            Compression::Automatic,
            TextureRole::BaseColour
            | TextureRole::Data
            | TextureRole::Emissive
            | TextureRole::Subsurface,
        ) => TextureEncoding::Bc7,
    }
}

/// Whether a texture in `encoding` comes out differently in each
/// [`CompressionQuality`], and so is made fast first, then again at high
/// quality. Only BC7 does.
#[must_use]
pub fn has_qualities(encoding: TextureEncoding) -> bool {
    encoding == TextureEncoding::Bc7
}

/// Every level of `mips` encoded in `encoding`, compressed at `quality`
/// when the encoding has qualities. Every processor of the machine takes
/// part.
///
/// # Errors
///
/// Fails when the chain is empty, which a chain never is.
pub fn encode(
    mips: &MipChain,
    encoding: TextureEncoding,
    quality: CompressionQuality,
) -> Result<EncodedTexture, InvalidEncodedTexture> {
    let levels = mips.levels();
    let Some(full) = levels.first() else {
        return Err(InvalidEncodedTexture);
    };
    let compressed = match encoding {
        TextureEncoding::Rgba8 => return Ok(EncodedTexture::uncompressed(mips)),
        TextureEncoding::Bc5 => levels.iter().map(compress_bc5).collect::<Result<_, _>>()?,
        TextureEncoding::Bc4 => levels.iter().map(compress_bc4).collect::<Result<_, _>>()?,
        TextureEncoding::Bc7 => {
            // Alpha costs precision elsewhere: it is kept only when the
            // texture shows through somewhere.
            let has_alpha = full
                .pixels()
                .chunks_exact(BYTES_PER_PIXEL)
                .any(|texel| texel[ALPHA] != OPAQUE);
            let settings = bc7_settings(quality, has_alpha);
            levels
                .iter()
                .map(|level| compress_bc7(level, &settings))
                .collect::<Result<_, _>>()?
        }
    };
    EncodedTexture::new(encoding, full.width(), full.height(), compressed)
}

/// The settings of Intel's BC7 compressor for a quality, with or without
/// alpha: its `very_fast` and `basic` profiles. Its `slow` profile takes
/// three times as long as `basic` for no difference the eye sees.
fn bc7_settings(quality: CompressionQuality, has_alpha: bool) -> bc7::EncodeSettings {
    match (quality, has_alpha) {
        (CompressionQuality::Fast, false) => bc7::opaque_very_fast_settings(),
        (CompressionQuality::Fast, true) => bc7::alpha_very_fast_settings(),
        (CompressionQuality::High, false) => bc7::opaque_basic_settings(),
        (CompressionQuality::High, true) => bc7::alpha_basic_settings(),
    }
}

/// One level in BC7.
fn compress_bc7(
    level: &Image,
    settings: &bc7::EncodeSettings,
) -> Result<Vec<u8>, InvalidEncodedTexture> {
    let aligned = BlockAligned::of(level);
    compress_in_strips(
        &aligned.texels,
        aligned.width,
        BYTES_PER_PIXEL,
        BLOCK_BYTES,
        &|strip, blocks| {
            bc7::compress_blocks_into(
                settings,
                &RgbaSurface {
                    data: strip.texels,
                    width: strip.width,
                    height: strip.rows,
                    stride: strip.stride,
                },
                blocks,
            );
        },
    )
}

/// One level in BC5, from its red and green.
fn compress_bc5(level: &Image) -> Result<Vec<u8>, InvalidEncodedTexture> {
    let aligned = BlockAligned::of(level);
    let red_green: Vec<u8> = aligned
        .texels
        .chunks_exact(BYTES_PER_PIXEL)
        .flat_map(|texel| [texel[0], texel[1]])
        .collect();
    compress_in_strips(
        &red_green,
        aligned.width,
        RED_GREEN_BYTES,
        BLOCK_BYTES,
        &|strip, blocks| {
            bc5::compress_blocks_into(
                &RgSurface {
                    data: strip.texels,
                    width: strip.width,
                    height: strip.rows,
                    stride: strip.stride,
                },
                blocks,
            );
        },
    )
}

/// One level in BC4, from its red.
fn compress_bc4(level: &Image) -> Result<Vec<u8>, InvalidEncodedTexture> {
    let aligned = BlockAligned::of(level);
    let red: Vec<u8> = aligned
        .texels
        .chunks_exact(BYTES_PER_PIXEL)
        .map(|texel| texel[0])
        .collect();
    compress_in_strips(
        &red,
        aligned.width,
        RED_BYTES,
        SINGLE_CHANNEL_BLOCK_BYTES,
        &|strip, blocks| {
            bc4::compress_blocks_into(
                &RSurface {
                    data: strip.texels,
                    width: strip.width,
                    height: strip.rows,
                    stride: strip.stride,
                },
                blocks,
            );
        },
    )
}

/// A level grown to whole blocks, its last column and row repeated: the
/// texels past the edge are never sampled, and repeating the edge keeps
/// them from spoiling the blocks they share with it.
struct BlockAligned {
    width: u32,
    texels: Vec<u8>,
}

impl BlockAligned {
    fn of(level: &Image) -> Self {
        let (width, height) = (level.width(), level.height());
        let (aligned_width, aligned_height) = (
            width.div_ceil(BLOCK_SIDE) * BLOCK_SIDE,
            height.div_ceil(BLOCK_SIDE) * BLOCK_SIDE,
        );
        let row_bytes = width as usize * BYTES_PER_PIXEL;
        let mut texels =
            Vec::with_capacity(aligned_width as usize * aligned_height as usize * BYTES_PER_PIXEL);
        for y in 0..aligned_height {
            let start = y.min(height - 1) as usize * row_bytes;
            let row = &level.pixels()[start..start + row_bytes];
            texels.extend_from_slice(row);
            let last = &row[row_bytes - BYTES_PER_PIXEL..];
            for _ in width..aligned_width {
                texels.extend_from_slice(last);
            }
        }
        Self {
            width: aligned_width,
            texels,
        }
    }
}

/// Rows of texels handed to a compressor, a whole number of blocks wide and
/// high.
struct Strip<'a> {
    /// Its texels, row after row.
    texels: &'a [u8],
    /// Texels in a row.
    width: u32,
    /// Number of rows.
    rows: u32,
    /// Bytes from the start of a row to the start of the next.
    stride: u32,
}

/// What compresses a strip into its blocks.
type StripCompressor<'a> = dyn Fn(Strip<'_>, &mut [u8]) + Sync + 'a;

/// Compresses texels a whole number of blocks wide and high, `texel_bytes`
/// each, into blocks of `block_bytes`, by strips of rows of blocks shared
/// among the processors.
///
/// # Errors
///
/// Fails when a row is too long for the compressor to be told its length.
fn compress_in_strips(
    texels: &[u8],
    width: u32,
    texel_bytes: usize,
    block_bytes: usize,
    compress: &StripCompressor<'_>,
) -> Result<Vec<u8>, InvalidEncodedTexture> {
    let side = BLOCK_SIDE as usize;
    let texel_row_bytes = width as usize * texel_bytes;
    let stride = u32::try_from(texel_row_bytes).map_err(|_| InvalidEncodedTexture)?;
    let block_row_bytes = width as usize / side * block_bytes;
    let block_rows = texels.len() / (texel_row_bytes * side);
    let mut blocks = vec![0; block_rows * block_row_bytes];
    let workers = thread::available_parallelism().map_or(1, NonZeroUsize::get);
    let rows_per_strip = block_rows.div_ceil(workers).max(1);
    thread::scope(|scope| {
        for (place, output) in blocks
            .chunks_mut(rows_per_strip * block_row_bytes)
            .enumerate()
        {
            let rows = output.len() / block_row_bytes * side;
            let start = place * rows_per_strip * side * texel_row_bytes;
            let strip_texels = &texels[start..start + rows * texel_row_bytes];
            #[expect(
                clippy::cast_possible_truncation,
                reason = "a strip has no more rows than the texture, whose height is a u32"
            )]
            let rows = rows as u32;
            scope.spawn(move || {
                compress(
                    Strip {
                        texels: strip_texels,
                        width,
                        rows,
                        stride,
                    },
                    output,
                );
            });
        }
    });
    Ok(blocks)
}

#[cfg(test)]
mod tests {
    use coriolis_core::encoded_texture::level_side;

    use super::*;

    /// Side of the texture the error of compression is measured on.
    const SIDE: u32 = 64;

    /// Largest mean difference per channel, in steps of a byte, allowed
    /// between the full image of a texture and its compressed version read
    /// back.
    const MEAN_ERROR_BOUND: f64 = 3.0;

    /// The same for the smaller levels, where each block holds more of the
    /// picture and so more change.
    const SMALL_LEVEL_ERROR_BOUND: f64 = 8.0;

    /// The error allowed at `level`.
    fn error_bound(level: u32) -> f64 {
        if level == 0 {
            MEAN_ERROR_BOUND
        } else {
            SMALL_LEVEL_ERROR_BOUND
        }
    }

    /// Decodes a level back to four bytes a texel.
    fn decode(texture: &EncodedTexture, level: u32) -> Image {
        let (width, height) = texture.level_size(level);
        let side = BLOCK_SIDE as usize;
        let blocks_wide = width.div_ceil(BLOCK_SIDE) as usize;
        let aligned_width = blocks_wide * side;
        let aligned_height = height.div_ceil(BLOCK_SIDE) as usize * side;
        let mut texels = vec![0; aligned_width * aligned_height * BYTES_PER_PIXEL];
        let pitch = aligned_width * BYTES_PER_PIXEL;
        let block_bytes = if texture.encoding() == TextureEncoding::Bc4 {
            SINGLE_CHANNEL_BLOCK_BYTES
        } else {
            BLOCK_BYTES
        };
        for (index, block) in texture.levels()[level as usize]
            .chunks_exact(block_bytes)
            .enumerate()
        {
            let (column, row) = (index % blocks_wide, index / blocks_wide);
            let start = (row * side * aligned_width + column * side) * BYTES_PER_PIXEL;
            match texture.encoding() {
                TextureEncoding::Bc7 => bcdec_rs::bc7(block, &mut texels[start..], pitch),
                TextureEncoding::Bc5 => {
                    let mut red_green = [0_u8; 4 * 4 * RED_GREEN_BYTES];
                    bcdec_rs::bc5(block, &mut red_green, side * RED_GREEN_BYTES, false);
                    for (place, pair) in red_green.chunks_exact(RED_GREEN_BYTES).enumerate() {
                        let at = start
                            + ((place / side) * aligned_width + place % side) * BYTES_PER_PIXEL;
                        texels[at..at + BYTES_PER_PIXEL]
                            .copy_from_slice(&[pair[0], pair[1], 0, OPAQUE]);
                    }
                }
                TextureEncoding::Bc4 => {
                    let mut red = [0_u8; 4 * 4 * RED_BYTES];
                    bcdec_rs::bc4(block, &mut red, side * RED_BYTES, false);
                    for (place, value) in red.into_iter().enumerate() {
                        let at = start
                            + ((place / side) * aligned_width + place % side) * BYTES_PER_PIXEL;
                        texels[at..at + BYTES_PER_PIXEL].copy_from_slice(&[value, 0, 0, OPAQUE]);
                    }
                }
                TextureEncoding::Rgba8 => unreachable!("not compressed"),
            }
        }
        Image::from_fn(width, height, |x, y| {
            let at = (y as usize * aligned_width + x as usize) * BYTES_PER_PIXEL;
            [texels[at], texels[at + 1], texels[at + 2], texels[at + 3]]
        })
    }

    /// Mean difference of the channels `channels` between two images.
    fn mean_error(a: &Image, b: &Image, channels: std::ops::Range<usize>) -> f64 {
        let mut total = 0.0;
        let mut count = 0.0;
        for (first, second) in a
            .pixels()
            .chunks_exact(BYTES_PER_PIXEL)
            .zip(b.pixels().chunks_exact(BYTES_PER_PIXEL))
        {
            for channel in channels.clone() {
                total += f64::from(first[channel].abs_diff(second[channel]));
                count += 1.0;
            }
        }
        total / count
    }

    /// Soft shading with some grain, as a painted texture is: a tint that
    /// drifts across the picture and a fine ripple.
    fn painted(width: u32, height: u32, with_alpha: bool) -> Image {
        Image::from_fn(width, height, |x, y| {
            let ripple = ((x * 7 + y * 3) % 32) as u8;
            [
                90 + u8::try_from(x * 60 / width).unwrap(),
                70 + u8::try_from(y * 40 / height).unwrap(),
                50 + ripple,
                if with_alpha && (x / 8 + y / 8) % 2 == 0 {
                    0
                } else {
                    OPAQUE
                },
            ]
        })
    }

    #[test]
    fn each_role_has_its_format_unless_the_file_keeps_it_uncompressed() {
        assert_eq!(
            encoding_for(TextureRole::BaseColour, Compression::Automatic),
            TextureEncoding::Bc7
        );
        assert_eq!(
            encoding_for(TextureRole::Data, Compression::Automatic),
            TextureEncoding::Bc7
        );
        assert_eq!(
            encoding_for(TextureRole::Emissive, Compression::Automatic),
            TextureEncoding::Bc7
        );
        assert_eq!(
            encoding_for(TextureRole::Normal, Compression::Automatic),
            TextureEncoding::Bc5
        );
        assert_eq!(
            encoding_for(TextureRole::Height, Compression::Automatic),
            TextureEncoding::Bc4
        );
        for role in TextureRole::ALL {
            assert_eq!(
                encoding_for(role, Compression::Uncompressed),
                TextureEncoding::Rgba8
            );
        }
        assert!(has_qualities(TextureEncoding::Bc7));
        assert!(!has_qualities(TextureEncoding::Bc5));
        assert!(!has_qualities(TextureEncoding::Bc4));
        assert!(!has_qualities(TextureEncoding::Rgba8));
    }

    #[test]
    fn a_colour_compressed_in_bc7_stays_close_to_its_source_in_both_qualities() {
        let mips = MipChain::build(painted(SIDE, SIDE, false), TextureRole::BaseColour, None);
        let mut errors = Vec::new();
        for quality in CompressionQuality::ALL {
            let texture = encode(&mips, TextureEncoding::Bc7, quality).unwrap();
            assert_eq!(texture.levels().len(), mips.levels().len());
            for (level, source) in (0..).zip(mips.levels()) {
                let error = mean_error(source, &decode(&texture, level), 0..BYTES_PER_PIXEL);
                assert!(
                    error < error_bound(level),
                    "{quality:?}, level {level}: {error}"
                );
            }
            errors.push(mean_error(&mips.levels()[0], &decode(&texture, 0), 0..3));
        }
        assert!(errors[1] <= errors[0], "{errors:?}");
    }

    #[test]
    fn the_alpha_of_a_cutout_survives_compression() {
        let mips = MipChain::build(
            painted(SIDE, SIDE, true),
            TextureRole::BaseColour,
            Some(0.5),
        );
        let texture = encode(&mips, TextureEncoding::Bc7, CompressionQuality::Fast).unwrap();
        let error = mean_error(&mips.levels()[0], &decode(&texture, 0), ALPHA..ALPHA + 1);
        assert!(error < MEAN_ERROR_BOUND, "{error}");
    }

    #[test]
    fn a_normal_map_keeps_its_first_two_components_in_bc5() {
        let mips = MipChain::build(painted(SIDE, SIDE, false), TextureRole::Normal, None);
        let texture = encode(&mips, TextureEncoding::Bc5, CompressionQuality::Fast).unwrap();
        assert_eq!(
            texture,
            encode(&mips, TextureEncoding::Bc5, CompressionQuality::High).unwrap()
        );
        for (level, source) in (0..).zip(mips.levels()) {
            let error = mean_error(source, &decode(&texture, level), 0..2);
            assert!(error < error_bound(level), "level {level}: {error}");
        }
    }

    #[test]
    fn a_height_map_keeps_its_red_in_bc4_at_an_eighth_of_the_memory() {
        let mips = MipChain::build(painted(SIDE, SIDE, false), TextureRole::Height, None);
        let texture = encode(&mips, TextureEncoding::Bc4, CompressionQuality::Fast).unwrap();
        assert_eq!(
            texture,
            encode(&mips, TextureEncoding::Bc4, CompressionQuality::High).unwrap()
        );
        // The full level, a whole number of blocks: smaller ones count a
        // block that reaches past the edge whole.
        assert_eq!(
            texture.levels()[0].len() * 8,
            mips.levels()[0].pixels().len()
        );
        for (level, source) in (0..).zip(mips.levels()) {
            let error = mean_error(source, &decode(&texture, level), 0..1);
            assert!(error < error_bound(level), "level {level}: {error}");
        }
        let odd = MipChain::build(painted(13, 6, false), TextureRole::Height, None);
        let texture = encode(&odd, TextureEncoding::Bc4, CompressionQuality::High).unwrap();
        assert_eq!(texture.levels().len(), 4);
        for (level, source) in (0..).zip(odd.levels()) {
            let error = mean_error(source, &decode(&texture, level), 0..1);
            assert!(error < error_bound(level), "level {level}: {error}");
        }
    }

    #[test]
    fn sides_that_are_not_whole_blocks_are_compressed_to_the_last_level() {
        let mips = MipChain::build(painted(13, 6, false), TextureRole::Data, None);
        let texture = encode(&mips, TextureEncoding::Bc7, CompressionQuality::High).unwrap();
        assert_eq!((texture.width(), texture.height()), (13, 6));
        assert_eq!(texture.levels().len(), 4);
        for (level, source) in (0..).zip(mips.levels()) {
            assert_eq!(
                texture.level_size(level),
                (level_side(13, level), level_side(6, level))
            );
            let error = mean_error(source, &decode(&texture, level), 0..BYTES_PER_PIXEL);
            assert!(error < error_bound(level), "level {level}: {error}");
        }
    }

    #[test]
    fn compressing_twice_gives_the_same_bytes() {
        let mips = MipChain::build(painted(SIDE, SIDE, true), TextureRole::BaseColour, None);
        for quality in CompressionQuality::ALL {
            assert_eq!(
                encode(&mips, TextureEncoding::Bc7, quality),
                encode(&mips, TextureEncoding::Bc7, quality)
            );
        }
    }

    #[test]
    fn a_texture_kept_uncompressed_is_its_chain() {
        let mips = MipChain::build(painted(8, 8, true), TextureRole::BaseColour, None);
        assert_eq!(
            encode(&mips, TextureEncoding::Rgba8, CompressionQuality::Fast),
            Ok(EncodedTexture::uncompressed(&mips))
        );
    }
}
