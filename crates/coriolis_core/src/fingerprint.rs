//! Fingerprints of bytes: a short number that changes when the bytes do.
//!
//! A fingerprint tells a stale file from a current one and recognises two
//! identical files. It is not suited to anything secret: making two
//! different contents share a fingerprint on purpose is easy.

use std::fmt;

/// Starting value of the FNV-1a hash on 64 bits.
const FNV_OFFSET_BASIS: u64 = 0xcbf2_9ce4_8422_2325;

/// Multiplier of the FNV-1a hash on 64 bits.
const FNV_PRIME: u64 = 0x0000_0100_0000_01b3;

/// The fingerprint of some bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Fingerprint(u64);

impl Fingerprint {
    /// The fingerprint of `bytes`.
    #[must_use]
    pub fn of(bytes: &[u8]) -> Self {
        Self(bytes.iter().fold(FNV_OFFSET_BASIS, |hash, byte| {
            (hash ^ u64::from(*byte)).wrapping_mul(FNV_PRIME)
        }))
    }

    /// One fingerprint for several, which changes when any of them or
    /// their order does.
    #[must_use]
    pub fn of_all(fingerprints: impl IntoIterator<Item = Self>) -> Self {
        let bytes: Vec<u8> = fingerprints
            .into_iter()
            .flat_map(|fingerprint| fingerprint.0.to_le_bytes())
            .collect();
        Self::of(&bytes)
    }

    /// A fingerprint read back from where its number was stored.
    #[must_use]
    pub fn from_number(number: u64) -> Self {
        Self(number)
    }

    /// The number to store the fingerprint as.
    #[must_use]
    pub fn number(self) -> u64 {
        self.0
    }
}

impl fmt::Display for Fingerprint {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{:016x}", self.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_contents_have_their_published_fingerprint() {
        // Reference values of FNV-1a on 64 bits.
        assert_eq!(Fingerprint::of(b"").number(), 0xcbf2_9ce4_8422_2325);
        assert_eq!(Fingerprint::of(b"a").number(), 0xaf63_dc4c_8601_ec8c);
        assert_eq!(Fingerprint::of(b"foobar").number(), 0x8594_4171_f739_67e8);
    }

    #[test]
    fn a_fingerprint_changes_with_the_bytes_and_with_their_order() {
        assert_ne!(Fingerprint::of(b"ab"), Fingerprint::of(b"ba"));
        let (a, b) = (Fingerprint::of(b"a"), Fingerprint::of(b"b"));
        assert_ne!(Fingerprint::of_all([a, b]), Fingerprint::of_all([b, a]));
        assert_eq!(Fingerprint::of_all([a, b]), Fingerprint::of_all([a, b]));
    }

    #[test]
    fn a_fingerprint_is_written_as_sixteen_hexadecimal_digits() {
        assert_eq!(
            Fingerprint::from_number(0xab).to_string(),
            "00000000000000ab"
        );
    }
}
