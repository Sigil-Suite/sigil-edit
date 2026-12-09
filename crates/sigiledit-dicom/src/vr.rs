// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The VR of an implicit-VR element, from the data dictionary.

use crate::Vr;

/// The VR an implicit-VR element with `tag` has:
///
/// - a group length (gggg,0000) is UL;
/// - in a private group, a Private Creator (gggg,0010–00FF) is LO and every
///   other element is UN;
/// - otherwise the dictionary's VR. Where it gives several, "OB or OW" is OW
///   (PS3.5 §A.1 for Pixel Data) and any other choice is the first one;
/// - a tag the dictionary does not know is UN.
pub(crate) fn implicit_vr(tag: u32) -> Vr {
    let element = tag & 0xFFFF;
    if element == 0 {
        return Vr::UL;
    }
    if sigiledit_standard::tag::is_private(tag) {
        return if (0x0010..=0x00FF).contains(&element) {
            Vr::LO
        } else {
            Vr::UN
        };
    }
    let Some(entry) = sigiledit_standard::element(tag) else {
        return Vr::UN;
    };
    let has = |vr: &str| entry.vr.iter().any(|v| v == vr);
    if has("OB") && has("OW") {
        return Vr::OW;
    }
    entry
        .vr
        .first()
        .and_then(|vr| <[u8; 2]>::try_from(vr.as_bytes()).ok())
        .map(Vr)
        .unwrap_or(Vr::UN)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn standard_tags_take_the_dictionary_vr() {
        assert_eq!(implicit_vr(0x0008_0060), Vr(*b"CS"));
        assert_eq!(implicit_vr(0x300A_011E), Vr(*b"DS"));
        assert_eq!(implicit_vr(0x0008_1115), Vr::SQ);
        // A repeating group (60xx,3000) Overlay Data is "OB or OW".
        assert_eq!(implicit_vr(0x6002_3000), Vr::OW);
    }

    #[test]
    fn a_choice_of_vrs_is_settled_by_rule() {
        assert_eq!(implicit_vr(0x7FE0_0010), Vr::OW);
        // (0028,0106) Smallest Image Pixel Value is "US or SS".
        assert_eq!(implicit_vr(0x0028_0106), Vr(*b"US"));
    }

    #[test]
    fn group_lengths_private_and_unknown_tags() {
        assert_eq!(implicit_vr(0x0008_0000), Vr::UL);
        assert_eq!(implicit_vr(0x0029_0000), Vr::UL);
        assert_eq!(implicit_vr(0x0029_0010), Vr::LO);
        assert_eq!(implicit_vr(0x0029_00FF), Vr::LO);
        assert_eq!(implicit_vr(0x0029_1001), Vr::UN);
        assert_eq!(implicit_vr(0x0029_0005), Vr::UN);
        assert_eq!(implicit_vr(0x0008_FFF0), Vr::UN);
        // Item tags have no VR in the dictionary.
        assert_eq!(implicit_vr(0xFFFE_E000), Vr::UN);
    }
}
