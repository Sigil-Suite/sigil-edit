// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! How a transfer syntax encodes the body of a file.

/// The byte order of tags, lengths and binary values.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ByteOrder {
    /// Least significant byte first.
    Little,
    /// Most significant byte first (Explicit VR Big Endian, retired).
    Big,
}

/// The encoding of a file's body, from its Transfer Syntax UID (0002,0010).
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct TransferSyntax {
    /// The UID with its trailing NUL or space padding removed. The raw value
    /// stays in the meta group.
    pub uid: String,
    /// Whether each element header carries its VR.
    pub explicit_vr: bool,
    /// The byte order of the body.
    pub byte_order: ByteOrder,
    /// Whether the body is a raw deflate stream that is inflated before it
    /// is parsed.
    pub deflated: bool,
}

/// Implicit VR Little Endian.
pub const IMPLICIT_VR_LITTLE_ENDIAN: &str = "1.2.840.10008.1.2";
/// Explicit VR Little Endian.
pub const EXPLICIT_VR_LITTLE_ENDIAN: &str = "1.2.840.10008.1.2.1";
/// Explicit VR Big Endian (retired).
pub const EXPLICIT_VR_BIG_ENDIAN: &str = "1.2.840.10008.1.2.2";
/// Deflated Explicit VR Little Endian.
pub const DEFLATED_EXPLICIT_VR_LITTLE_ENDIAN: &str = "1.2.840.10008.1.2.1.99";
/// JPIP Referenced Deflate, whose body is deflated as well.
pub const JPIP_REFERENCED_DEFLATE: &str = "1.2.840.10008.1.2.4.95";

impl TransferSyntax {
    /// The encoding `uid` stands for. Trailing NUL or space padding is
    /// ignored. A UID this crate does not know is taken to be Explicit VR
    /// Little Endian, which every encapsulated transfer syntax uses.
    pub fn from_uid(uid: &str) -> Self {
        let uid = uid.trim_end_matches(['\0', ' ']);
        let (explicit_vr, byte_order, deflated) = match uid {
            IMPLICIT_VR_LITTLE_ENDIAN => (false, ByteOrder::Little, false),
            EXPLICIT_VR_BIG_ENDIAN => (true, ByteOrder::Big, false),
            DEFLATED_EXPLICIT_VR_LITTLE_ENDIAN | JPIP_REFERENCED_DEFLATE => {
                (true, ByteOrder::Little, true)
            }
            _ => (true, ByteOrder::Little, false),
        };
        TransferSyntax {
            uid: uid.to_owned(),
            explicit_vr,
            byte_order,
            deflated,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_uncompressed_syntaxes_map_to_their_encodings() {
        let implicit = TransferSyntax::from_uid("1.2.840.10008.1.2\0");
        assert_eq!(implicit.uid, "1.2.840.10008.1.2");
        assert!(!implicit.explicit_vr && !implicit.deflated);
        assert_eq!(implicit.byte_order, ByteOrder::Little);

        let big = TransferSyntax::from_uid("1.2.840.10008.1.2.2 ");
        assert!(big.explicit_vr && !big.deflated);
        assert_eq!(big.byte_order, ByteOrder::Big);

        for uid in [DEFLATED_EXPLICIT_VR_LITTLE_ENDIAN, JPIP_REFERENCED_DEFLATE] {
            let deflated = TransferSyntax::from_uid(uid);
            assert!(deflated.explicit_vr && deflated.deflated);
            assert_eq!(deflated.byte_order, ByteOrder::Little);
        }
    }

    #[test]
    fn an_unknown_uid_is_explicit_vr_little_endian() {
        for uid in ["1.2.840.10008.1.2.4.90", "9.9.9", ""] {
            let ts = TransferSyntax::from_uid(uid);
            assert!(ts.explicit_vr && !ts.deflated, "{uid}");
            assert_eq!(ts.byte_order, ByteOrder::Little, "{uid}");
        }
    }
}
