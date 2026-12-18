//! Writing values to bytes and reading them back, for network packets.
//!
//! Every layout is explicit: values follow each other with no padding, and
//! numbers are little-endian. Reading never trusts what it reads: a packet
//! that is too short or holds a number that is not finite is an error, never
//! a panic.

use thiserror::Error;

use crate::math::{Vec3, ViewAngles};

/// Reason a sequence of bytes could not be read.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum ByteError {
    /// The bytes end before the value does.
    #[error("the data ends too early")]
    Truncated,
    /// Bytes are left after the last value.
    #[error("the data is longer than expected")]
    TooLong,
    /// A value cannot be what the bytes say.
    #[error("invalid {0}")]
    Invalid(&'static str),
}

/// Appends values to a growing sequence of bytes.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ByteWriter {
    bytes: Vec<u8>,
}

impl ByteWriter {
    /// A writer with nothing written.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Number of bytes written so far.
    #[must_use]
    pub fn len(&self) -> usize {
        self.bytes.len()
    }

    /// Whether nothing was written.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.bytes.is_empty()
    }

    /// The bytes written so far.
    #[must_use]
    pub fn as_slice(&self) -> &[u8] {
        &self.bytes
    }

    /// The bytes written.
    #[must_use]
    pub fn into_bytes(self) -> Vec<u8> {
        self.bytes
    }

    /// Writes one byte.
    pub fn u8(&mut self, value: u8) {
        self.bytes.push(value);
    }

    /// Writes a truth value as one byte, 0 or 1.
    pub fn bool(&mut self, value: bool) {
        self.u8(u8::from(value));
    }

    /// Writes two bytes.
    pub fn u16(&mut self, value: u16) {
        self.raw(&value.to_le_bytes());
    }

    /// Writes four bytes.
    pub fn u32(&mut self, value: u32) {
        self.raw(&value.to_le_bytes());
    }

    /// Writes eight bytes.
    pub fn u64(&mut self, value: u64) {
        self.raw(&value.to_le_bytes());
    }

    /// Writes a number as four bytes.
    pub fn f32(&mut self, value: f32) {
        self.raw(&value.to_le_bytes());
    }

    /// Writes a vector as three numbers.
    pub fn vec3(&mut self, value: Vec3) {
        for component in value.to_array() {
            self.f32(component);
        }
    }

    /// Writes view angles as two numbers: yaw, then pitch.
    pub fn view_angles(&mut self, value: ViewAngles) {
        self.f32(value.yaw());
        self.f32(value.pitch());
    }

    /// Writes bytes as they are, without their length.
    pub fn raw(&mut self, bytes: &[u8]) {
        self.bytes.extend_from_slice(bytes);
    }

    /// Writes how many values follow, on eight bytes.
    pub fn count(&mut self, count: usize) {
        // A count always fits 64 bits on the platforms the engine targets.
        self.u64(count as u64);
    }

    /// Writes a text as its length in bytes, then its bytes in UTF-8.
    pub fn text(&mut self, text: &str) {
        self.count(text.len());
        self.raw(text.as_bytes());
    }

    /// Writes zero bytes until `length` bytes are written in total. Does
    /// nothing when that many already are.
    pub fn pad_to(&mut self, length: usize) {
        if self.bytes.len() < length {
            self.bytes.resize(length, 0);
        }
    }
}

/// Reads values from a sequence of bytes, front to back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ByteReader<'a> {
    rest: &'a [u8],
}

impl<'a> ByteReader<'a> {
    /// A reader at the start of `bytes`.
    #[must_use]
    pub fn new(bytes: &'a [u8]) -> Self {
        Self { rest: bytes }
    }

    /// Number of bytes not read yet.
    #[must_use]
    pub fn remaining(&self) -> usize {
        self.rest.len()
    }

    /// Checks that everything was read.
    ///
    /// # Errors
    ///
    /// Fails when bytes are left.
    pub fn finish(&self) -> Result<(), ByteError> {
        if self.rest.is_empty() {
            Ok(())
        } else {
            Err(ByteError::TooLong)
        }
    }

    /// Reads the next `count` bytes as they are.
    ///
    /// # Errors
    ///
    /// Fails when fewer bytes are left.
    pub fn raw(&mut self, count: usize) -> Result<&'a [u8], ByteError> {
        let (taken, rest) = self
            .rest
            .split_at_checked(count)
            .ok_or(ByteError::Truncated)?;
        self.rest = rest;
        Ok(taken)
    }

    /// Reads every byte that is left.
    pub fn rest(&mut self) -> &'a [u8] {
        std::mem::take(&mut self.rest)
    }

    fn array<const N: usize>(&mut self) -> Result<[u8; N], ByteError> {
        self.raw(N)?.try_into().map_err(|_| ByteError::Truncated)
    }

    /// Reads one byte.
    ///
    /// # Errors
    ///
    /// Fails when no byte is left.
    pub fn u8(&mut self) -> Result<u8, ByteError> {
        Ok(u8::from_le_bytes(self.array()?))
    }

    /// Reads a truth value.
    ///
    /// # Errors
    ///
    /// Fails when no byte is left or when the byte is neither 0 nor 1.
    pub fn bool(&mut self) -> Result<bool, ByteError> {
        match self.u8()? {
            0 => Ok(false),
            1 => Ok(true),
            _ => Err(ByteError::Invalid("truth value")),
        }
    }

    /// Reads two bytes.
    ///
    /// # Errors
    ///
    /// Fails when fewer bytes are left.
    pub fn u16(&mut self) -> Result<u16, ByteError> {
        Ok(u16::from_le_bytes(self.array()?))
    }

    /// Reads four bytes.
    ///
    /// # Errors
    ///
    /// Fails when fewer bytes are left.
    pub fn u32(&mut self) -> Result<u32, ByteError> {
        Ok(u32::from_le_bytes(self.array()?))
    }

    /// Reads eight bytes.
    ///
    /// # Errors
    ///
    /// Fails when fewer bytes are left.
    pub fn u64(&mut self) -> Result<u64, ByteError> {
        Ok(u64::from_le_bytes(self.array()?))
    }

    /// Reads how many values follow, each taking at least `value_size`
    /// bytes.
    ///
    /// # Errors
    ///
    /// Fails when fewer than eight bytes are left, or when the bytes left
    /// cannot hold that many values: a damaged count never makes a reader
    /// set aside more memory than the data it reads.
    pub fn count(&mut self, value_size: usize) -> Result<usize, ByteError> {
        let count = usize::try_from(self.u64()?).map_err(|_| ByteError::Truncated)?;
        match count.checked_mul(value_size) {
            Some(needed) if needed <= self.rest.len() => Ok(count),
            _ => Err(ByteError::Truncated),
        }
    }

    /// Reads a text written by [`ByteWriter::text`].
    ///
    /// # Errors
    ///
    /// Fails when the bytes end before the text does, or when they are not
    /// UTF-8.
    pub fn text(&mut self) -> Result<&'a str, ByteError> {
        let length = self.count(1)?;
        std::str::from_utf8(self.raw(length)?).map_err(|_| ByteError::Invalid("text"))
    }

    /// Reads a finite number.
    ///
    /// # Errors
    ///
    /// Fails when fewer than four bytes are left, or when they hold an
    /// infinity or no number at all.
    pub fn f32(&mut self) -> Result<f32, ByteError> {
        let value = f32::from_le_bytes(self.array()?);
        if value.is_finite() {
            Ok(value)
        } else {
            Err(ByteError::Invalid("number"))
        }
    }

    /// Reads a vector of three finite numbers.
    ///
    /// # Errors
    ///
    /// Fails as [`ByteReader::f32`] does.
    pub fn vec3(&mut self) -> Result<Vec3, ByteError> {
        Ok(Vec3::new(self.f32()?, self.f32()?, self.f32()?))
    }

    /// Reads view angles; the yaw is wrapped and the pitch limited as
    /// [`ViewAngles::new`] does.
    ///
    /// # Errors
    ///
    /// Fails as [`ByteReader::f32`] does.
    pub fn view_angles(&mut self) -> Result<ViewAngles, ByteError> {
        Ok(ViewAngles::new(self.f32()?, self.f32()?))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_text_is_read_back_and_a_damaged_one_is_refused() {
        let mut writer = ByteWriter::new();
        writer.text("crate é");
        writer.count(3);
        let bytes = writer.into_bytes();
        let mut reader = ByteReader::new(&bytes);
        assert_eq!(reader.text(), Ok("crate é"));
        // Three values of one byte each do not fit in what is left.
        assert_eq!(reader.count(1), Err(ByteError::Truncated));

        let mut writer = ByteWriter::new();
        writer.count(2);
        writer.raw(&[0xff, 0xfe]);
        let bytes = writer.into_bytes();
        assert_eq!(
            ByteReader::new(&bytes).text(),
            Err(ByteError::Invalid("text"))
        );
        // A count that claims more than the data holds is refused before
        // anything is set aside for it.
        let mut writer = ByteWriter::new();
        writer.u64(u64::MAX);
        let bytes = writer.into_bytes();
        assert_eq!(ByteReader::new(&bytes).count(4), Err(ByteError::Truncated));
    }

    #[test]
    fn values_are_read_back_as_they_were_written() {
        let mut writer = ByteWriter::new();
        writer.u8(7);
        writer.bool(true);
        writer.u16(0xBEEF);
        writer.u32(0xDEAD_BEEF);
        writer.u64(0x0123_4567_89AB_CDEF);
        writer.f32(-1.5);
        writer.vec3(Vec3::new(1.0, -2.0, 3.5));
        writer.view_angles(ViewAngles::new(0.5, -0.25));
        writer.raw(&[9, 8]);

        let bytes = writer.into_bytes();
        let mut reader = ByteReader::new(&bytes);
        assert_eq!(reader.u8(), Ok(7));
        assert_eq!(reader.bool(), Ok(true));
        assert_eq!(reader.u16(), Ok(0xBEEF));
        assert_eq!(reader.u32(), Ok(0xDEAD_BEEF));
        assert_eq!(reader.u64(), Ok(0x0123_4567_89AB_CDEF));
        assert_eq!(reader.f32(), Ok(-1.5));
        assert_eq!(reader.vec3(), Ok(Vec3::new(1.0, -2.0, 3.5)));
        assert_eq!(reader.view_angles(), Ok(ViewAngles::new(0.5, -0.25)));
        assert_eq!(reader.raw(2), Ok(&[9, 8][..]));
        assert_eq!(reader.finish(), Ok(()));
    }

    #[test]
    fn numbers_are_little_endian() {
        let mut writer = ByteWriter::new();
        writer.u16(0x0102);
        assert_eq!(writer.as_slice(), [0x02, 0x01]);
    }

    #[test]
    fn reading_past_the_end_is_an_error() {
        let mut reader = ByteReader::new(&[1, 2, 3]);
        assert_eq!(reader.u32(), Err(ByteError::Truncated));
        assert_eq!(reader.u16(), Ok(0x0201));
        assert_eq!(reader.finish(), Err(ByteError::TooLong));
        assert_eq!(reader.rest(), [3]);
        assert_eq!(reader.u8(), Err(ByteError::Truncated));
    }

    #[test]
    fn numbers_that_are_not_finite_are_refused() {
        for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            let mut writer = ByteWriter::new();
            writer.f32(bad);
            let bytes = writer.into_bytes();
            assert!(ByteReader::new(&bytes).f32().is_err());
        }
        assert!(ByteReader::new(&[2]).bool().is_err());
    }

    #[test]
    fn padding_only_ever_adds_bytes() {
        let mut writer = ByteWriter::new();
        writer.u16(1);
        writer.pad_to(5);
        assert_eq!(writer.len(), 5);
        writer.pad_to(3);
        assert_eq!(writer.as_slice(), [1, 0, 0, 0, 0]);
    }
}
