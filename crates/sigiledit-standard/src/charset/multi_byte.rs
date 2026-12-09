// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The multi-byte character sets: the 94×94 sets of PS3.3 Table C.12-4
//! (JIS X 0208, JIS X 0212, KS X 1001 and GB 2312), used with ISO 2022 code
//! extensions, and the sets of Table C.12-5 that encode a whole value on
//! their own (UTF-8, GB 18030 and GBK).
//!
//! - UTF-8 is read and written with the standard library.
//! - GB 18030 and GBK are read and written with `encoding_rs`, through the
//!   calls that report an error and never put in a replacement character.
//!   GBK is checked to be two-byte GBK first, because `encoding_rs` reads
//!   GBK as GB 18030 (as the WHATWG Encoding Standard does). For the same
//!   reason € is not written in GBK: `encoding_rs` would write it as the
//!   single byte 80H of code page 936, which is not two-byte GBK.
//! - Each 94×94 set is a table built once by reading every cell, as EUC
//!   bytes, with the `encoding_rs` decoder of the encoding that holds it:
//!   EUC-JP for JIS X 0208 and, after 8EH, JIS X 0212; EUC-KR for KS X 1001;
//!   GBK for GB 2312. Those encodings hold more than the national standards,
//!   so each table keeps only the rows of its standard and drops the cells
//!   that [`extra_cells`] lists. The table sizes are unit tested against the
//!   standards' character counts. A few JIS X 0208 cells read as JIS maps
//!   them rather than as Windows does ([`standard_characters`]); the Windows
//!   characters are not written, so every character written reads back as
//!   itself.

use std::collections::HashMap;
use std::sync::OnceLock;

use encoding_rs::{
    DecoderResult, EUC_JP, EUC_KR, EncoderResult, Encoding, GB18030, GBK as GBK_ENCODING,
};

use crate::schema::Codec;

use super::{DecodeError, DecodeProblem};

/// One 94×94 set: the character of each cell, and the cell of each
/// character.
struct Table {
    /// Row-major, row 1 cell 1 first; `None` where the set has no character.
    cells: Vec<Option<char>>,
    reverse: HashMap<char, [u8; 2]>,
}

/// The rows a national standard uses, 1 to 94.
fn rows(codec: Codec) -> &'static [std::ops::RangeInclusive<u8>] {
    match codec {
        // JIS X 0208-1990: non-kanji in rows 1 to 8, kanji in 16 to 84. Row
        // 13 and rows 89 to 92 of EUC-JP are NEC and IBM vendor additions.
        Codec::JisX0208 => &[1..=8, 16..=84],
        // JIS X 0212-1990: non-kanji in rows 2, 6, 7, 9, 10 and 11, kanji
        // in 16 to 77.
        Codec::JisX0212 => &[2..=2, 6..=7, 9..=11, 16..=77],
        // KS X 1001: every row but 41 (C9H) and 94 (FEH), which are
        // user-defined.
        Codec::KsX1001 => &[1..=40, 42..=93],
        // GB 2312-80: symbols in rows 1 to 9, hanzi in 16 to 87. Rows 10 to
        // 15 and 88 to 94 are user-defined in GBK.
        Codec::Gb2312 => &[1..=9, 16..=87],
        _ => &[],
    }
}

/// Cells, as a row and a range of cells, that the WHATWG index behind
/// `encoding_rs` fills inside the rows of [`rows`] but the national standard
/// leaves empty. Each list was checked cell by cell against an independent
/// GB 2312 table (Python's `gb2312` codec), and the table sizes are tested.
fn extra_cells(codec: Codec) -> &'static [(u8, std::ops::RangeInclusive<u8>)] {
    match codec {
        // GBK and GB 18030 fill cells of GB 2312's symbol rows that
        // GB 2312-80 leaves empty.
        Codec::Gb2312 => &[
            // Small Roman numerals ⅰ to ⅹ (GBK).
            (2, 1..=10),
            // € (GB 18030).
            (2, 67..=67),
            // Vertical presentation forms ︐ to ︖ (GB 18030), and ︵ to ︴
            // (GBK).
            (6, 57..=63),
            (6, 64..=85),
            // ɑ ḿ ń ň ǹ ɡ, after the pinyin letters (GBK).
            (8, 27..=32),
        ],
        _ => &[],
    }
}

/// Cells whose character in the national standard's own mapping to Unicode
/// differs from the WHATWG index, with that character. The reader gives
/// this one and the writer accepts only this one, so that a value never
/// reads back as other characters than were written: the WHATWG character
/// is reported as not encodable.
///
/// The WHATWG JIS X 0208 index follows Windows code page 932 in row 1 and
/// row 2; JIS X 0208 itself, as the Unicode Consortium's `JIS0208.TXT`,
/// Python and most DICOM toolkits map it, has these. GB 2312 keeps the
/// WHATWG characters (· and — at row 1 cells 4 and 10), which are those of
/// GB 18030, so a Chinese text reads the same in `ISO 2022 IR 58`, GBK and
/// GB18030.
fn standard_characters(codec: Codec) -> &'static [((u8, u8), char)] {
    match codec {
        Codec::JisX0208 => &[
            // WAVE DASH, not FULLWIDTH TILDE.
            ((1, 33), '\u{301C}'),
            // DOUBLE VERTICAL LINE, not PARALLEL TO.
            ((1, 34), '\u{2016}'),
            // MINUS SIGN, not FULLWIDTH HYPHEN-MINUS.
            ((1, 61), '\u{2212}'),
            // ¢, £ and ¬, not their fullwidth forms.
            ((1, 81), '\u{00A2}'),
            ((1, 82), '\u{00A3}'),
            ((2, 44), '\u{00AC}'),
        ],
        _ => &[],
    }
}

/// The `encoding_rs` bytes of row `row`, cell `cell` of a 94×94 set.
fn euc_bytes(codec: Codec, row: u8, cell: u8) -> (&'static Encoding, Vec<u8>) {
    let pair = [0xA0 + row, 0xA0 + cell];
    match codec {
        Codec::JisX0208 => (EUC_JP, pair.to_vec()),
        Codec::JisX0212 => (EUC_JP, vec![0x8F, pair[0], pair[1]]),
        Codec::KsX1001 => (EUC_KR, pair.to_vec()),
        _ => (GBK_ENCODING, pair.to_vec()),
    }
}

/// Whether `character` is in a Private Use Area, where `encoding_rs` puts
/// user-defined and vendor cells that no national standard defines.
fn private_use(character: char) -> bool {
    matches!(u32::from(character), 0xE000..=0xF8FF | 0xF0000..=0x10FFFF)
}

fn build(codec: Codec) -> Table {
    let extra = extra_cells(codec);
    let standard = standard_characters(codec);
    let mut cells = vec![None; 94 * 94];
    let mut reverse = HashMap::new();
    for range in rows(codec) {
        for row in range.clone() {
            for cell in 1..=94 {
                if extra
                    .iter()
                    .any(|(r, cells)| *r == row && cells.contains(&cell))
                {
                    continue;
                }
                let (encoding, bytes) = euc_bytes(codec, row, cell);
                let Some(text) =
                    encoding.decode_without_bom_handling_and_without_replacement(&bytes)
                else {
                    continue;
                };
                let mut chars = text.chars();
                let (Some(character), None) = (chars.next(), chars.next()) else {
                    continue;
                };
                if character.is_ascii() || private_use(character) {
                    continue;
                }
                let bytes = [0x20 + row, 0x20 + cell];
                let read = standard
                    .iter()
                    .find(|(at, _)| *at == (row, cell))
                    .map_or(character, |&(_, own)| own);
                cells[usize::from(row - 1) * 94 + usize::from(cell - 1)] = Some(read);
                reverse.entry(read).or_insert(bytes);
            }
        }
    }
    Table { cells, reverse }
}

fn table(codec: Codec) -> Option<&'static Table> {
    static JIS_X_0208: OnceLock<Table> = OnceLock::new();
    static JIS_X_0212: OnceLock<Table> = OnceLock::new();
    static KS_X_1001: OnceLock<Table> = OnceLock::new();
    static GB_2312: OnceLock<Table> = OnceLock::new();
    let lock = match codec {
        Codec::JisX0208 => &JIS_X_0208,
        Codec::JisX0212 => &JIS_X_0212,
        Codec::KsX1001 => &KS_X_1001,
        Codec::Gb2312 => &GB_2312,
        _ => return None,
    };
    Some(lock.get_or_init(|| build(codec)))
}

/// The character of the two bytes `first` and `second` of a 94×94 set, each
/// 21H to 7EH (the bytes of G1 with their high bit cleared), or `None` if
/// the set has no character there.
pub(super) fn decode_pair(codec: Codec, first: u8, second: u8) -> Option<char> {
    let in_range = |b: u8| (0x21..=0x7E).contains(&b);
    if !in_range(first) || !in_range(second) {
        return None;
    }
    let index = usize::from(first - 0x21) * 94 + usize::from(second - 0x21);
    table(codec)?.cells[index]
}

/// The two bytes, each 21H to 7EH, of `character` in a 94×94 set, or `None`
/// if the set does not hold it.
pub(super) fn encode_pair(codec: Codec, character: char) -> Option<[u8; 2]> {
    table(codec)?.reverse.get(&character).copied()
}

/// The `encoding_rs` encoding of a whole-value codec other than UTF-8.
fn whole_encoding(codec: Codec) -> &'static Encoding {
    if codec == Codec::Gbk {
        GBK_ENCODING
    } else {
        GB18030
    }
}

/// The offset of the first byte of `bytes` that is not GBK's: a four-byte
/// GB 18030 sequence (its second byte is 30H to 39H, which no GBK trail
/// byte is), or a lead byte GBK does not have.
fn not_gbk(bytes: &[u8]) -> Option<usize> {
    let mut at = 0;
    while let Some(&byte) = bytes.get(at) {
        if byte < 0x80 {
            at += 1;
        } else if byte == 0x80 || byte == 0xFF || bytes.get(at + 1).is_some_and(u8::is_ascii_digit)
        {
            return Some(at);
        } else {
            at += 2;
        }
    }
    None
}

/// A whole value in UTF-8, GB 18030 or GBK.
pub(super) fn decode_whole(codec: Codec, bytes: &[u8]) -> Result<String, DecodeError> {
    let undefined = |offset: usize| DecodeError {
        offset,
        problem: match bytes.get(offset) {
            Some(&byte) => DecodeProblem::UndefinedByte(byte),
            None => DecodeProblem::IncompleteCharacter,
        },
    };
    if codec == Codec::Utf8 {
        return std::str::from_utf8(bytes)
            .map(str::to_owned)
            .map_err(|e| DecodeError {
                offset: e.valid_up_to(),
                problem: DecodeProblem::InvalidUtf8,
            });
    }
    if codec == Codec::Gbk
        && let Some(offset) = not_gbk(bytes)
    {
        return Err(undefined(offset));
    }
    let mut decoder = whole_encoding(codec).new_decoder_without_bom_handling();
    let capacity = decoder
        .max_utf8_buffer_length_without_replacement(bytes.len())
        .expect("a value's length fits in memory");
    let mut text = String::with_capacity(capacity);
    let (result, read) = decoder.decode_to_string_without_replacement(bytes, &mut text, true);
    match result {
        DecoderResult::InputEmpty => Ok(text),
        DecoderResult::Malformed(bad, after) => {
            let offset = read - usize::from(after) - usize::from(bad);
            if offset + usize::from(bad) == bytes.len() {
                // The input ended inside a character.
                Err(DecodeError {
                    offset,
                    problem: DecodeProblem::IncompleteCharacter,
                })
            } else {
                Err(undefined(offset))
            }
        }
        DecoderResult::OutputFull => unreachable!("the buffer holds the longest output"),
    }
}

/// The bytes of `text` in UTF-8, GB 18030 or GBK, or the position (in
/// characters) of the first character the set cannot hold.
pub(super) fn encode_whole(codec: Codec, text: &str) -> Result<Vec<u8>, (usize, char)> {
    if codec == Codec::Utf8 {
        return Ok(text.as_bytes().to_vec());
    }
    // The WHATWG GBK encoder writes € as 80H (code page 936), a byte that
    // two-byte GBK does not have and that [`decode_whole`] rejects.
    if codec == Codec::Gbk
        && let Some(at) = text.chars().position(|c| c == '€')
    {
        return Err((at, '€'));
    }
    let mut encoder = whole_encoding(codec).new_encoder();
    let capacity = encoder
        .max_buffer_length_from_utf8_without_replacement(text.len())
        .expect("a value's length fits in memory");
    let mut out = Vec::with_capacity(capacity);
    let (result, read) = encoder.encode_from_utf8_to_vec_without_replacement(text, &mut out, true);
    match result {
        EncoderResult::InputEmpty => Ok(out),
        EncoderResult::Unmappable(character) => {
            let start = read - character.len_utf8();
            Err((text[..start].chars().count(), character))
        }
        EncoderResult::OutputFull => unreachable!("the buffer holds the longest output"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn size(codec: Codec) -> usize {
        table(codec).unwrap().cells.iter().flatten().count()
    }

    #[test]
    fn each_94x94_table_holds_its_national_standard() {
        // JIS X 0208-1990: 524 non-kanji and 6 355 kanji.
        assert_eq!(size(Codec::JisX0208), 6879);
        // JIS X 0212-1990: 266 non-kanji and 5 801 kanji.
        assert_eq!(size(Codec::JisX0212), 6067);
        // KS X 1001: 8 224 characters (986 symbols, 2 350 hangul and 4 888
        // hanja), plus € and ® at row 2 cells 70 and 71, which KS X 1001:1998
        // added. The ㉾ that KS X 1001:2002 added at cell 72 is not in the
        // WHATWG index.
        assert_eq!(size(Codec::KsX1001), 8224 + 2);
        // GB 2312-80: 682 symbols and 6 763 hanzi.
        assert_eq!(size(Codec::Gb2312), 7445);
    }

    #[test]
    fn every_cell_reads_back_from_its_character() {
        for codec in [
            Codec::JisX0208,
            Codec::JisX0212,
            Codec::KsX1001,
            Codec::Gb2312,
        ] {
            for first in 0x21..=0x7E {
                for second in 0x21..=0x7E {
                    if let Some(character) = decode_pair(codec, first, second) {
                        assert_eq!(
                            encode_pair(codec, character),
                            Some([first, second]),
                            "{codec:?} {first:02X}{second:02X} {character}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn the_94x94_sets_read_known_cells_and_hold_nothing_else() {
        assert_eq!(decode_pair(Codec::JisX0208, 0x3B, 0x33), Some('山'));
        assert_eq!(encode_pair(Codec::JisX0208, '田'), Some([0x45, 0x44]));
        assert_eq!(decode_pair(Codec::JisX0212, 0x30, 0x21), Some('丂'));
        assert_eq!(decode_pair(Codec::KsX1001, 0x7B, 0x73), Some('洪'));
        assert_eq!(decode_pair(Codec::Gb2312, 0x55, 0x45), Some('张'));
        // Row 13 of EUC-JP is NEC's ①, not JIS X 0208.
        assert_eq!(decode_pair(Codec::JisX0208, 0x2D, 0x21), None);
        assert_eq!(encode_pair(Codec::JisX0208, '①'), None);
        // JIS X 0208's own mapping is read and written; Windows' is not
        // encodable, so that it is never read back as another character.
        assert_eq!(decode_pair(Codec::JisX0208, 0x21, 0x41), Some('\u{301C}'));
        assert_eq!(encode_pair(Codec::JisX0208, '\u{301C}'), Some([0x21, 0x41]));
        for windows in [
            '\u{FF5E}', '\u{2225}', '\u{FF0D}', '\u{FFE0}', '\u{FFE1}', '\u{FFE2}',
        ] {
            assert_eq!(encode_pair(Codec::JisX0208, windows), None, "{windows}");
        }
        for (own, bytes) in [
            ('\u{301C}', [0x21, 0x41]),
            ('\u{2016}', [0x21, 0x42]),
            ('\u{2212}', [0x21, 0x5D]),
            ('\u{00A2}', [0x21, 0x71]),
            ('\u{00A3}', [0x21, 0x72]),
            ('\u{00AC}', [0x22, 0x4C]),
        ] {
            assert_eq!(encode_pair(Codec::JisX0208, own), Some(bytes), "{own}");
            assert_eq!(decode_pair(Codec::JisX0208, bytes[0], bytes[1]), Some(own));
        }
        // ⅰ is GBK's and € GB 18030's, not GB 2312's.
        assert_eq!(encode_pair(Codec::Gb2312, '€'), None);
        assert_eq!(decode_pair(Codec::Gb2312, 0x22, 0x21), None);
        assert_eq!(encode_pair(Codec::Gb2312, 'ⅰ'), None);
        // A character the set does not hold, and bytes out of range.
        assert_eq!(encode_pair(Codec::KsX1001, 'é'), None);
        assert_eq!(encode_pair(Codec::Gb2312, 'A'), None);
        assert_eq!(decode_pair(Codec::Gb2312, 0x20, 0x21), None);
    }

    #[test]
    fn utf8_reads_and_writes_any_text_and_reports_invalid_bytes() {
        assert_eq!(
            decode_whole(Codec::Utf8, "山田".as_bytes()).unwrap(),
            "山田"
        );
        assert_eq!(
            encode_whole(Codec::Utf8, "山田").unwrap(),
            "山田".as_bytes()
        );
        assert_eq!(
            decode_whole(Codec::Utf8, b"ab\xFFc"),
            Err(DecodeError {
                offset: 2,
                problem: DecodeProblem::InvalidUtf8
            })
        );
    }

    #[test]
    fn gb18030_and_gbk_read_and_write_without_replacing() {
        for codec in [Codec::Gb18030, Codec::Gbk] {
            assert_eq!(decode_whole(codec, b"Wang^\xCD\xF5").unwrap(), "Wang^王");
            assert_eq!(encode_whole(codec, "Wang^王").unwrap(), b"Wang^\xCD\xF5");
            assert_eq!(
                decode_whole(codec, b"Wang^\xCD"),
                Err(DecodeError {
                    offset: 5,
                    problem: DecodeProblem::IncompleteCharacter
                })
            );
            assert_eq!(
                decode_whole(codec, b"a\xFFb").unwrap_err().offset,
                1,
                "FFH is no lead byte"
            );
        }
        // GB 18030 holds every character, 𠀀 in four bytes; GBK does not
        // hold 𠀀.
        assert_eq!(
            encode_whole(Codec::Gb18030, "é𠀀").unwrap(),
            b"\xA8\xA6\x95\x32\x82\x36"
        );
        assert_eq!(
            decode_whole(Codec::Gb18030, b"\xA8\xA6\x95\x32\x82\x36").unwrap(),
            "é𠀀"
        );
        assert_eq!(encode_whole(Codec::Gbk, "ab𠀀"), Err((2, '𠀀')));
        // € is GB 18030's two bytes A2E3H, and round-trips there. GBK has no
        // €: it is reported as not encodable rather than written as the
        // 80H of code page 936, which the GBK reader rejects.
        assert_eq!(encode_whole(Codec::Gb18030, "1€").unwrap(), b"1\xA2\xE3");
        assert_eq!(decode_whole(Codec::Gb18030, b"1\xA2\xE3").unwrap(), "1€");
        assert_eq!(encode_whole(Codec::Gbk, "王1€"), Err((2, '€')));
        assert_eq!(
            decode_whole(Codec::Gbk, b"1\x80"),
            Err(DecodeError {
                offset: 1,
                problem: DecodeProblem::UndefinedByte(0x80)
            })
        );
        assert_eq!(
            decode_whole(Codec::Gbk, b"a\x81\x30\x89\x37"),
            Err(DecodeError {
                offset: 1,
                problem: DecodeProblem::UndefinedByte(0x81)
            }),
            "a four-byte sequence is GB 18030, not GBK"
        );
    }
}
