//! A texture with every mip level, its texels laid out as the graphics card
//! reads them: as decoded, four bytes a texel, or compressed in blocks of 4
//! by 4 texels.
//!
//! Import makes it, the cache keeps it, the renderer copies it as it is.
//! Nothing here compresses anything: that is the importer's work, which the
//! server never compiles.

use thiserror::Error;

use crate::bytes::{ByteError, ByteReader, ByteWriter};
use crate::image::BYTES_PER_PIXEL;
use crate::texture::{MipChain, mip_level_count};

/// Texels a block of a compressed texture covers along each side.
pub const BLOCK_SIDE: u32 = 4;

/// Bytes of one block of BC5 or BC7.
const BLOCK_BYTES: usize = 16;

/// Bytes of one block of BC4, which holds one channel: half a block of BC5.
const SINGLE_CHANNEL_BLOCK_BYTES: usize = 8;

/// How the texels of a texture are laid out, on the graphics card as in
/// the cache. Whether colours are sRGB follows from what the texture holds,
/// not from this.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TextureEncoding {
    /// Four bytes a texel, red, green, blue and alpha, as decoded: not
    /// compressed.
    Rgba8,
    /// BC5: red and green only, 16 bytes per block of 4 by 4 texels. For
    /// normal maps, whose third component the shaders work out from the
    /// other two.
    Bc5,
    /// BC7: red, green, blue and alpha, 16 bytes per block of 4 by 4
    /// texels.
    Bc7,
    /// BC4: red only, 8 bytes per block of 4 by 4 texels. For height maps
    /// and masks, which hold one value.
    Bc4,
}

impl TextureEncoding {
    /// Every encoding, in this order.
    pub const ALL: [Self; 4] = [Self::Rgba8, Self::Bc5, Self::Bc7, Self::Bc4];

    /// Whether texels are grouped in blocks of [`BLOCK_SIDE`] by
    /// [`BLOCK_SIDE`].
    #[must_use]
    pub fn is_compressed(self) -> bool {
        match self {
            Self::Rgba8 => false,
            Self::Bc5 | Self::Bc7 | Self::Bc4 => true,
        }
    }

    /// Bytes of one block, or of one texel when it is not compressed.
    fn unit_bytes(self) -> usize {
        match self {
            Self::Rgba8 => BYTES_PER_PIXEL,
            Self::Bc5 | Self::Bc7 => BLOCK_BYTES,
            Self::Bc4 => SINGLE_CHANNEL_BLOCK_BYTES,
        }
    }

    /// Bytes a level of `width` by `height` texels takes: a block that
    /// reaches past the edge counts whole.
    #[must_use]
    pub fn level_bytes(self, width: u32, height: u32) -> usize {
        // A size read from a damaged file must not overflow.
        let units = if self.is_compressed() {
            blocks_along(width).saturating_mul(blocks_along(height))
        } else {
            (width as usize).saturating_mul(height as usize)
        };
        units.saturating_mul(self.unit_bytes())
    }

    /// The number that stands for the encoding in a file.
    fn code(self) -> u8 {
        match self {
            Self::Rgba8 => 0,
            Self::Bc5 => 1,
            Self::Bc7 => 2,
            Self::Bc4 => 3,
        }
    }

    /// The encoding a number of a file stands for.
    fn from_code(code: u8) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|encoding| encoding.code() == code)
    }
}

/// Number of blocks along a side of `side` texels.
fn blocks_along(side: u32) -> usize {
    side.div_ceil(BLOCK_SIDE) as usize
}

/// Length of a side at mip level `level`, when the full image has `side`
/// texels along it: halved at each level, rounded down, never below one.
#[must_use]
pub fn level_side(side: u32, level: u32) -> u32 {
    side.checked_shr(level).unwrap_or(0).max(1)
}

/// Levels that do not make an encoded texture of the size and encoding
/// they are given for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
#[error("the levels do not have the number or the sizes the texture calls for")]
pub struct InvalidEncodedTexture;

/// Reason the bytes of an encoded texture cannot be read.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum EncodedTextureError {
    /// The bytes are cut short or hold an unknown value.
    #[error(transparent)]
    Bytes(#[from] ByteError),
    /// The levels do not fit the texture.
    #[error(transparent)]
    Levels(#[from] InvalidEncodedTexture),
}

/// A texture with every level of its chain, the full image first and each
/// next one half the size of the one before down to one texel, its texels
/// laid out as its encoding says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EncodedTexture {
    encoding: TextureEncoding,
    width: u32,
    height: u32,
    levels: Vec<Vec<u8>>,
}

impl EncodedTexture {
    /// Puts a texture together from its levels.
    ///
    /// # Errors
    ///
    /// Fails when the texture has no texel, or when the levels are not the
    /// number or the sizes a texture of that size and encoding has.
    pub fn new(
        encoding: TextureEncoding,
        width: u32,
        height: u32,
        levels: Vec<Vec<u8>>,
    ) -> Result<Self, InvalidEncodedTexture> {
        let fits = width > 0
            && height > 0
            && levels.len() == mip_level_count(width, height) as usize
            && (0..).zip(&levels).all(|(level, bytes)| {
                bytes.len()
                    == encoding.level_bytes(level_side(width, level), level_side(height, level))
            });
        if fits {
            Ok(Self {
                encoding,
                width,
                height,
                levels,
            })
        } else {
            Err(InvalidEncodedTexture)
        }
    }

    /// A chain of levels as it is, not compressed.
    #[must_use]
    pub fn uncompressed(mips: &MipChain) -> Self {
        let levels = mips.levels();
        let (width, height) = levels
            .first()
            .map_or((1, 1), |full| (full.width(), full.height()));
        Self {
            encoding: TextureEncoding::Rgba8,
            width,
            height,
            levels: levels.iter().map(|level| level.pixels().to_vec()).collect(),
        }
    }

    /// How its texels are laid out.
    #[must_use]
    pub fn encoding(&self) -> TextureEncoding {
        self.encoding
    }

    /// Number of texels in a row of the full image.
    #[must_use]
    pub fn width(&self) -> u32 {
        self.width
    }

    /// Number of rows of the full image.
    #[must_use]
    pub fn height(&self) -> u32 {
        self.height
    }

    /// The bytes of each level, the full image first.
    #[must_use]
    pub fn levels(&self) -> &[Vec<u8>] {
        &self.levels
    }

    /// Width and height in texels of level `level`.
    #[must_use]
    pub fn level_size(&self, level: u32) -> (u32, u32) {
        (
            level_side(self.width, level),
            level_side(self.height, level),
        )
    }

    /// Number of bytes of every level together.
    #[must_use]
    pub fn byte_count(&self) -> usize {
        self.levels.iter().map(Vec::len).sum()
    }

    /// The texture as bytes, which [`EncodedTexture::from_bytes`] reads
    /// back.
    #[must_use]
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut writer = ByteWriter::new();
        writer.u8(self.encoding.code());
        writer.u32(self.width);
        writer.u32(self.height);
        for level in &self.levels {
            writer.raw(level);
        }
        writer.into_bytes()
    }

    /// Reads a texture written by [`EncodedTexture::to_bytes`].
    ///
    /// # Errors
    ///
    /// Fails when the bytes are cut short, too long, name an unknown
    /// encoding, or do not hold what the size they give calls for. Nothing
    /// is set aside before the size is found to match the bytes.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, EncodedTextureError> {
        let mut reader = ByteReader::new(bytes);
        let encoding = TextureEncoding::from_code(reader.u8()?)
            .ok_or(ByteError::Invalid("texture encoding"))?;
        let (width, height) = (reader.u32()?, reader.u32()?);
        if width == 0 || height == 0 {
            return Err(InvalidEncodedTexture.into());
        }
        let sizes: Vec<usize> = (0..mip_level_count(width, height))
            .map(|level| encoding.level_bytes(level_side(width, level), level_side(height, level)))
            .collect();
        let total = sizes
            .iter()
            .fold(0_usize, |total, size| total.saturating_add(*size));
        if total != reader.remaining() {
            return Err(InvalidEncodedTexture.into());
        }
        let mut levels = Vec::with_capacity(sizes.len());
        for size in sizes {
            levels.push(reader.raw(size)?.to_vec());
        }
        reader.finish()?;
        Ok(Self::new(encoding, width, height, levels)?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::image::Image;
    use crate::texture::TextureRole;

    /// A texture of 5 by 3 texels in BC7: blocks of two by one, then one.
    fn compressed() -> EncodedTexture {
        let levels = vec![
            vec![1; 2 * BLOCK_BYTES],
            vec![2; BLOCK_BYTES],
            vec![3; BLOCK_BYTES],
        ];
        EncodedTexture::new(TextureEncoding::Bc7, 5, 3, levels).unwrap()
    }

    #[test]
    fn a_block_past_the_edge_counts_whole() {
        assert_eq!(TextureEncoding::Bc7.level_bytes(1, 1), BLOCK_BYTES);
        assert_eq!(TextureEncoding::Bc5.level_bytes(5, 4), 2 * BLOCK_BYTES);
        assert_eq!(TextureEncoding::Bc7.level_bytes(8, 9), 2 * 3 * BLOCK_BYTES);
        assert_eq!(
            TextureEncoding::Bc4.level_bytes(8, 9),
            2 * 3 * SINGLE_CHANNEL_BLOCK_BYTES
        );
        assert_eq!(
            TextureEncoding::Bc4.level_bytes(1, 1),
            SINGLE_CHANNEL_BLOCK_BYTES
        );
        assert_eq!(
            TextureEncoding::Rgba8.level_bytes(5, 3),
            5 * 3 * BYTES_PER_PIXEL
        );
    }

    #[test]
    fn sides_halve_down_to_one() {
        assert_eq!(level_side(4096, 0), 4096);
        assert_eq!(level_side(4096, 12), 1);
        assert_eq!(level_side(5, 1), 2);
        assert_eq!(level_side(5, 3), 1);
        assert_eq!(level_side(1, 40), 1);
    }

    #[test]
    fn levels_must_fit_the_texture() {
        let fitting = compressed();
        assert_eq!(fitting.level_size(1), (2, 1));
        assert_eq!(fitting.byte_count(), 4 * BLOCK_BYTES);
        let mut missing = fitting.levels().to_vec();
        missing.pop();
        assert_eq!(
            EncodedTexture::new(TextureEncoding::Bc7, 5, 3, missing),
            Err(InvalidEncodedTexture)
        );
        let mut short = fitting.levels().to_vec();
        short[0].pop();
        assert_eq!(
            EncodedTexture::new(TextureEncoding::Bc7, 5, 3, short),
            Err(InvalidEncodedTexture)
        );
        assert_eq!(
            EncodedTexture::new(TextureEncoding::Bc7, 0, 3, Vec::new()),
            Err(InvalidEncodedTexture)
        );
    }

    #[test]
    fn a_chain_kept_uncompressed_is_its_pixels() {
        let mips = MipChain::build(
            Image::plain(6, 2, [10, 20, 30, 40]),
            TextureRole::Data,
            None,
        );
        let texture = EncodedTexture::uncompressed(&mips);
        assert_eq!(texture.encoding(), TextureEncoding::Rgba8);
        assert_eq!((texture.width(), texture.height()), (6, 2));
        assert_eq!(texture.levels().len(), mips.levels().len());
        assert_eq!(texture.byte_count(), mips.byte_count());
        assert_eq!(texture.levels()[1], mips.levels()[1].pixels());
    }

    #[test]
    fn a_texture_is_read_back_from_its_bytes() {
        let texture = compressed();
        assert_eq!(EncodedTexture::from_bytes(&texture.to_bytes()), Ok(texture));
        let single_channel = EncodedTexture::new(
            TextureEncoding::Bc4,
            5,
            3,
            vec![
                vec![1; 2 * SINGLE_CHANNEL_BLOCK_BYTES],
                vec![2; SINGLE_CHANNEL_BLOCK_BYTES],
                vec![3; SINGLE_CHANNEL_BLOCK_BYTES],
            ],
        )
        .unwrap();
        assert_eq!(
            EncodedTexture::from_bytes(&single_channel.to_bytes()),
            Ok(single_channel)
        );
    }

    #[test]
    fn damaged_bytes_are_refused_without_a_panic() {
        let bytes = compressed().to_bytes();
        for length in 0..bytes.len() {
            assert!(
                EncodedTexture::from_bytes(&bytes[..length]).is_err(),
                "{length}"
            );
        }
        let mut longer = bytes.clone();
        longer.push(0);
        assert!(EncodedTexture::from_bytes(&longer).is_err());
        let mut unknown = bytes.clone();
        unknown[0] = u8::MAX;
        assert!(EncodedTexture::from_bytes(&unknown).is_err());
        // A size far larger than the bytes sets nothing aside.
        for encoding in [TextureEncoding::Rgba8, TextureEncoding::Bc7] {
            let mut huge = bytes.clone();
            huge[0] = encoding.code();
            huge[1..9].fill(u8::MAX);
            assert!(EncodedTexture::from_bytes(&huge).is_err());
        }
    }
}
