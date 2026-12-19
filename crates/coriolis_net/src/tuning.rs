//! Tuning values on their way from a server to a client.
//!
//! A set of values travels as the text of its data file. A text that does
//! not fit in one packet is cut in parts, each sent in a packet of its
//! own, and put back together by the client once every part arrived. A
//! client says which revision of each set it holds with every packet it
//! sends, and a server sends the parts again until it hears the right one.

use crate::packet::{MAX_TUNING_PART_LENGTH, MAX_TUNING_PARTS, TuningPart, TuningRecord};

impl TuningPart {
    /// Cuts `text`, the revision `revision` of the set `record`, in the
    /// parts that carry it, in order. Nothing is returned for a text
    /// longer than [`crate::MAX_TUNING_TEXT_LENGTH`] bytes.
    #[must_use]
    pub fn cut(record: TuningRecord, revision: u32, text: &str) -> Option<Vec<Self>> {
        let bytes = text.as_bytes();
        let count = bytes.len().div_ceil(MAX_TUNING_PART_LENGTH).max(1);
        if count > MAX_TUNING_PARTS {
            return None;
        }
        let count = u8::try_from(count).ok()?;
        let mut parts = bytes.chunks(MAX_TUNING_PART_LENGTH);
        (0..count)
            .map(|index| {
                Some(Self {
                    record,
                    revision,
                    index,
                    count,
                    bytes: parts.next().unwrap_or_default().to_vec(),
                })
            })
            .collect()
    }
}

/// The parts received so far of one revision of a set of values.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Pending {
    revision: u32,
    parts: Vec<Option<Vec<u8>>>,
}

/// Puts back together the tuning values a client receives in parts.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct TuningAssembly {
    /// What is being received of each set, in the order of
    /// [`TuningRecord::ALL`].
    pending: [Option<Pending>; TuningRecord::ALL.len()],
}

impl TuningAssembly {
    /// Nothing received yet.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Takes a part, in whatever order parts arrive and however many
    /// times each does. Returns the whole text once every part of its
    /// revision arrived; a text that is not text is dropped. A part of
    /// another revision than the one being received starts over: a
    /// server sends one revision of a set at a time.
    pub fn take(&mut self, part: TuningPart) -> Option<String> {
        let slot = self.pending.get_mut(part.record.index())?;
        let count = usize::from(part.count);
        let is_same = slot.as_ref().is_some_and(|pending| {
            pending.revision == part.revision && pending.parts.len() == count
        });
        if !is_same {
            *slot = Some(Pending {
                revision: part.revision,
                parts: vec![None; count],
            });
        }
        let pending = slot.as_mut()?;
        *pending.parts.get_mut(usize::from(part.index))? = Some(part.bytes);
        if pending.parts.iter().any(Option::is_none) {
            return None;
        }
        let bytes: Vec<u8> = slot.take()?.parts.into_iter().flatten().flatten().collect();
        String::from_utf8(bytes).ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A text of `length` characters, two bytes each on average, so that
    /// parts end in the middle of one.
    fn text(length: usize) -> String {
        "é→x".chars().cycle().take(length).collect()
    }

    #[test]
    fn a_short_text_is_one_part_and_an_empty_one_too() {
        for text in ["", "(speed: 4.0)"] {
            let parts = TuningPart::cut(TuningRecord::Movement, 3, text).unwrap();
            assert_eq!(parts.len(), 1);
            assert_eq!((parts[0].index, parts[0].count), (0, 1));
            let mut assembly = TuningAssembly::new();
            assert_eq!(assembly.take(parts[0].clone()).as_deref(), Some(text));
        }
    }

    #[test]
    fn a_long_text_arrives_whole_in_whatever_order_its_parts_do() {
        let text = text(3 * MAX_TUNING_PART_LENGTH);
        let parts = TuningPart::cut(TuningRecord::Surfaces, 7, &text).unwrap();
        assert!(parts.len() > 3);
        assert!(
            parts
                .iter()
                .all(|part| part.bytes.len() <= MAX_TUNING_PART_LENGTH)
        );

        let mut assembly = TuningAssembly::new();
        let (last, others) = parts.split_last().unwrap();
        // The parts of another set do not mix in.
        let other_set = TuningPart::cut(TuningRecord::Shooting, 7, "(a: 1)").unwrap();
        for part in others.iter().rev() {
            assert_eq!(assembly.take(part.clone()), None);
            // A part that arrives twice counts once.
            assert_eq!(assembly.take(part.clone()), None);
        }
        assert_eq!(
            assembly.take(other_set[0].clone()).as_deref(),
            Some("(a: 1)")
        );
        assert_eq!(assembly.take(last.clone()), Some(text));
    }

    #[test]
    fn a_new_revision_starts_over() {
        let old =
            TuningPart::cut(TuningRecord::Surfaces, 1, &text(MAX_TUNING_PART_LENGTH)).unwrap();
        let new_text = text(MAX_TUNING_PART_LENGTH * 3 / 4);
        let new = TuningPart::cut(TuningRecord::Surfaces, 2, &new_text).unwrap();
        assert_eq!((old.len(), new.len()), (2, 2));
        let mut assembly = TuningAssembly::new();
        assert_eq!(assembly.take(old[0].clone()), None);
        assert_eq!(assembly.take(new[1].clone()), None);
        // What is left of the old revision completes nothing, and makes
        // the new one start over: a server sends it again until it is
        // acknowledged.
        assert_eq!(assembly.take(old[1].clone()), None);
        assert_eq!(assembly.take(new[0].clone()), None);
        assert_eq!(assembly.take(new[1].clone()), Some(new_text));
    }

    #[test]
    fn a_text_longer_than_its_parts_can_carry_is_not_cut() {
        let longest = "x".repeat(MAX_TUNING_PART_LENGTH * MAX_TUNING_PARTS);
        let parts = TuningPart::cut(TuningRecord::Surfaces, 1, &longest).unwrap();
        assert_eq!(parts.len(), MAX_TUNING_PARTS);
        let too_long = format!("{longest}x");
        assert_eq!(TuningPart::cut(TuningRecord::Surfaces, 1, &too_long), None);
    }

    #[test]
    fn bytes_that_are_not_text_are_dropped() {
        let part = TuningPart {
            record: TuningRecord::Movement,
            revision: 1,
            index: 0,
            count: 1,
            bytes: vec![0xFF, 0xFE],
        };
        assert_eq!(TuningAssembly::new().take(part), None);
    }
}
