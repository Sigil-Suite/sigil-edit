// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Where a new private element goes (requirement 4.7, PS3.5 7.8.1): the
//! block of its Private Creator in an odd group, reserved first when the
//! creator has none there, and the element number within the block.
//!
//! [`private_slot`] works it out for one data set, and changes nothing;
//! [`creator_block`] gives the block alone, where a pasted private element
//! goes:
//!
//! - A creator already reserved in the group keeps its block. Creators are
//!   compared exactly, after the padding is trimmed, as the parser reads a
//!   reservation's value.
//! - A new creator gets the lowest free block: the lowest `xx` in
//!   0x10–0xFF with neither a reservation (gggg,00xx) nor any element in
//!   (gggg,xx00–xxFF).
//! - The element gets the lowest free number `yy` in 0x00–0xFF of
//!   (gggg,xxyy).
//!
//! When the group has no free block, or the block no free number, it says
//! so, and nothing is added. Adding an element and its reservation is
//! [`Workspace::add_private_element`](crate::Workspace::add_private_element)'s.

use std::fmt;

use sigiledit_dicom::{DataSet, Value};

use crate::tags::rows::tag_text;

/// Where a new private element goes in a data set.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PrivateSlot {
    /// The reservation (gggg,00xx) to add for a new creator; `None` when the
    /// creator already has the block.
    pub reservation: Option<u32>,
    /// The block, `xx`.
    pub block: u8,
    /// The element's tag, (gggg,xxyy).
    pub element: u32,
}

/// Why no private element can be added. Nothing was added.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PrivateSlotError {
    /// The group is not a private group: it is even, one of 0001–0007, or
    /// FFFF.
    BadGroup {
        /// The group.
        group: u16,
    },
    /// The Private Creator cannot be stored: it is empty, or not a valid LO
    /// value in the file's character set.
    BadCreator {
        /// Why, as a sentence.
        reason: String,
    },
    /// Every block of the group, (gggg,0010–00FF), is taken.
    NoFreeBlock {
        /// The group.
        group: u16,
    },
    /// Every element number of the creator's block is taken.
    NoFreeElement {
        /// The group.
        group: u16,
        /// The block, `xx`.
        block: u8,
        /// The creator.
        creator: String,
    },
}

impl fmt::Display for PrivateSlotError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            PrivateSlotError::BadGroup { group } => write!(
                f,
                "Group {group:04X} is not a private group: use an odd group from 0009 to FFFD. \
                 Nothing was added."
            ),
            PrivateSlotError::BadCreator { reason } => {
                write!(
                    f,
                    "The Private Creator can't be used: {reason} Nothing was added."
                )
            }
            PrivateSlotError::NoFreeBlock { group } => write!(
                f,
                "Group {group:04X} has no free private block: ({group:04X},0010) to \
                 ({group:04X},00FF) are all taken. Nothing was added."
            ),
            PrivateSlotError::NoFreeElement {
                group,
                block,
                creator,
            } => write!(
                f,
                "The block of \"{creator}\", ({group:04X},{block:02X}00) to \
                 ({group:04X},{block:02X}FF), has no free element number. Nothing was added."
            ),
        }
    }
}

impl std::error::Error for PrivateSlotError {}

/// Whether `group` is a private group an element can be added to: odd, and
/// not 0001, 0003, 0005, 0007 (PS3.5 7.1) or FFFF.
pub fn is_private_group(group: u16) -> bool {
    group % 2 == 1 && group > 0x0007 && group != 0xFFFF
}

/// A Private Creator's value as the parser reads it: padding trimmed.
pub(crate) fn creator_text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes)
        .trim_end_matches(['\0', ' '])
        .trim_start_matches(' ')
        .to_owned()
}

/// The creator reserved at (`group`,00`block`) of `data_set`, if any.
fn reserved(data_set: &DataSet, group: u16, block: u8) -> Option<String> {
    let tag = u32::from(group) << 16 | u32::from(block);
    match &data_set.get(tag)?.value {
        Value::Bytes(bytes) => Some(creator_text(bytes)),
        _ => None,
    }
}

/// The block of `creator` in `group` of `data_set`: the block it already
/// has, with no reservation to add, or the lowest free block, with the
/// reservation (gggg,00xx) to add for it. `creator` is compared with its
/// padding trimmed. Changes nothing. Pasting a private element moves it
/// into this block.
pub fn creator_block(
    data_set: &DataSet,
    group: u16,
    creator: &str,
) -> Result<(Option<u32>, u8), PrivateSlotError> {
    if !is_private_group(group) {
        return Err(PrivateSlotError::BadGroup { group });
    }
    let creator = creator_text(creator.as_bytes());
    if creator.is_empty() {
        return Err(PrivateSlotError::BadCreator {
            reason: "it is empty.".to_owned(),
        });
    }
    let base = u32::from(group) << 16;
    let has = |tag: u32| data_set.elements.iter().any(|e| e.tag == tag);
    let existing = (0x10..=0xFFu8)
        .find(|&block| reserved(data_set, group, block).as_deref() == Some(&creator));
    if let Some(block) = existing {
        return Ok((None, block));
    }
    let free = (0x10..=0xFFu8).find(|&block| {
        let start = base | u32::from(block) << 8;
        !has(base | u32::from(block))
            && !data_set
                .elements
                .iter()
                .any(|e| (start..=start | 0xFF).contains(&e.tag))
    });
    let block = free.ok_or(PrivateSlotError::NoFreeBlock { group })?;
    Ok((Some(base | u32::from(block)), block))
}

/// Where a new private element of `creator` goes in `group` of `data_set`:
/// see the module's documentation. `creator` is compared with its padding
/// trimmed. Changes nothing.
pub fn private_slot(
    data_set: &DataSet,
    group: u16,
    creator: &str,
) -> Result<PrivateSlot, PrivateSlotError> {
    let (reservation, block) = creator_block(data_set, group, creator)?;
    let base = u32::from(group) << 16;
    let has = |tag: u32| data_set.elements.iter().any(|e| e.tag == tag);
    let start = base | u32::from(block) << 8;
    let element = (0..=0xFFu32)
        .map(|number| start | number)
        .find(|&tag| !has(tag))
        .ok_or_else(|| PrivateSlotError::NoFreeElement {
            group,
            block,
            creator: creator_text(creator.as_bytes()),
        })?;
    Ok(PrivateSlot {
        reservation,
        block,
        element,
    })
}

impl PrivateSlot {
    /// What adding it does, for the panel: *Reserves (0009,0011) · adds
    /// (0009,1100)*, or *Adds (0009,1002)* in a block already reserved.
    pub fn preview(&self) -> String {
        match self.reservation {
            Some(reservation) => format!(
                "Reserves {} · adds {}",
                tag_text(reservation),
                tag_text(self.element)
            ),
            None => format!("Adds {}", tag_text(self.element)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tags::path::tests::text;

    /// `creator` reserved at (0009,00`block`), padded to even length.
    fn reservation(block: u8, creator: &str) -> sigiledit_dicom::Element {
        let mut bytes = creator.as_bytes().to_vec();
        if bytes.len() % 2 == 1 {
            bytes.push(b' ');
        }
        text(0x0009_0000 | u32::from(block), b"LO", &bytes)
    }

    fn data_set(elements: Vec<sigiledit_dicom::Element>) -> DataSet {
        DataSet { elements }
    }

    // @req-4.7 @unit: a new creator gets the lowest free block.
    #[test]
    fn a_new_creator_gets_the_lowest_free_block() {
        let set = data_set(vec![
            reservation(0x10, "SIGIL CORPUS 1.0"),
            text(0x0009_1001, b"LO", b"VALUE "),
        ]);
        let slot = private_slot(&set, 0x0009, "SIGIL TEST").unwrap();
        assert_eq!(
            slot,
            PrivateSlot {
                reservation: Some(0x0009_0011),
                block: 0x11,
                element: 0x0009_1100,
            }
        );
        assert_eq!(slot.preview(), "Reserves (0009,0011) · adds (0009,1100)");
        // An empty group starts at 0x10.
        let slot = private_slot(&data_set(Vec::new()), 0x0011, "X").unwrap();
        assert_eq!(slot.reservation, Some(0x0011_0010));
        assert_eq!(slot.element, 0x0011_1000);
    }

    #[test]
    fn a_block_with_elements_but_no_reservation_is_not_free() {
        // (0009,1100) has no reservation, but its block is in use.
        let set = data_set(vec![
            reservation(0x10, "A"),
            text(0x0009_1100, b"UN", b"XX"),
        ]);
        let slot = private_slot(&set, 0x0009, "B").unwrap();
        assert_eq!(slot.reservation, Some(0x0009_0012));
        assert_eq!(slot.element, 0x0009_1200);
    }

    // @req-4.7 @unit: an existing creator keeps its block and reserves
    // nothing.
    #[test]
    fn an_existing_creator_reuses_its_block_with_no_reservation() {
        let set = data_set(vec![
            reservation(0x10, "OTHER"),
            reservation(0x11, "SIGIL TEST"),
            text(0x0009_1100, b"LO", b"A "),
            text(0x0009_1101, b"LO", b"B "),
        ]);
        let slot = private_slot(&set, 0x0009, "SIGIL TEST").unwrap();
        assert_eq!(
            slot,
            PrivateSlot {
                reservation: None,
                block: 0x11,
                element: 0x0009_1102,
            }
        );
        assert_eq!(slot.preview(), "Adds (0009,1102)");
        // Padding does not make another creator; case does.
        assert_eq!(
            private_slot(&set, 0x0009, " SIGIL TEST ")
                .unwrap()
                .reservation,
            None
        );
        assert_eq!(
            private_slot(&set, 0x0009, "sigil test")
                .unwrap()
                .reservation,
            Some(0x0009_0012)
        );
    }

    // @req-4.7 @unit: a pasted private element's block: the creator's own,
    // or the lowest free one with its reservation.
    #[test]
    fn creator_block_finds_the_creators_block_or_the_lowest_free_one() {
        let set = data_set(vec![
            reservation(0x10, "OTHER"),
            reservation(0x12, "SIGIL TEST"),
            text(0x0009_1200, b"LO", b"A "),
        ]);
        assert_eq!(creator_block(&set, 0x0009, "SIGIL TEST"), Ok((None, 0x12)));
        assert_eq!(creator_block(&set, 0x0009, "OTHER "), Ok((None, 0x10)));
        assert_eq!(
            creator_block(&set, 0x0009, "NEW"),
            Ok((Some(0x0009_0011), 0x11))
        );
        // Another group has no block yet; a full block still is the block.
        assert_eq!(
            creator_block(&set, 0x0011, "SIGIL TEST"),
            Ok((Some(0x0011_0010), 0x10))
        );
        let mut full = vec![reservation(0x10, "FULL")];
        full.extend((0..=0xFFu32).map(|n| text(0x0009_1000 | n, b"UN", b"")));
        assert_eq!(
            creator_block(&data_set(full), 0x0009, "FULL"),
            Ok((None, 0x10))
        );
        // The refusals private_slot gives.
        assert_eq!(
            creator_block(&set, 0x0008, "X"),
            Err(PrivateSlotError::BadGroup { group: 0x0008 })
        );
        assert!(matches!(
            creator_block(&set, 0x0009, "  "),
            Err(PrivateSlotError::BadCreator { .. })
        ));
    }

    // @req-4.7 @unit: the lowest free element number.
    #[test]
    fn the_element_gets_the_lowest_free_number() {
        let set = data_set(vec![
            reservation(0x10, "C"),
            text(0x0009_1000, b"LO", b"A "),
            text(0x0009_1001, b"LO", b"B "),
            text(0x0009_1003, b"LO", b"D "),
        ]);
        assert_eq!(
            private_slot(&set, 0x0009, "C").unwrap().element,
            0x0009_1002
        );
    }

    // @req-4.7 @unit: no free block, or no free number: nothing to add.
    #[test]
    fn a_full_group_or_block_is_refused() {
        let full: Vec<_> = (0x10..=0xFFu8)
            .map(|block| reservation(block, &format!("C{block:02X}")))
            .collect();
        let refused = private_slot(&data_set(full), 0x0009, "NEW").unwrap_err();
        assert_eq!(refused, PrivateSlotError::NoFreeBlock { group: 0x0009 });
        assert_eq!(
            refused.to_string(),
            "Group 0009 has no free private block: (0009,0010) to (0009,00FF) are all taken. \
             Nothing was added."
        );

        let mut block = vec![reservation(0x10, "FULL")];
        block.extend((0..=0xFFu32).map(|n| text(0x0009_1000 | n, b"UN", b"")));
        let refused = private_slot(&data_set(block), 0x0009, "FULL").unwrap_err();
        assert_eq!(
            refused,
            PrivateSlotError::NoFreeElement {
                group: 0x0009,
                block: 0x10,
                creator: "FULL".to_owned(),
            }
        );
        assert_eq!(
            refused.to_string(),
            "The block of \"FULL\", (0009,1000) to (0009,10FF), has no free element number. \
             Nothing was added."
        );
    }

    #[test]
    fn only_odd_groups_from_0009_and_a_named_creator_are_taken() {
        let set = data_set(Vec::new());
        for group in [0x0008, 0x0003, 0x0001, 0xFFFF] {
            assert_eq!(
                private_slot(&set, group, "X"),
                Err(PrivateSlotError::BadGroup { group }),
                "{group:04X}"
            );
        }
        assert!(private_slot(&set, 0x0009, "X").is_ok());
        assert!(private_slot(&set, 0xFFFD, "X").is_ok());
        assert_eq!(
            PrivateSlotError::BadGroup { group: 8 }.to_string(),
            "Group 0008 is not a private group: use an odd group from 0009 to FFFD. Nothing was \
             added."
        );
        assert!(matches!(
            private_slot(&set, 0x0009, "  "),
            Err(PrivateSlotError::BadCreator { .. })
        ));
    }
}
