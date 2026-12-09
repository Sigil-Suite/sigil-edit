// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The `.DS_Store` file, in which Finder keeps a folder's view: the
//! window's bounds and chrome, the icon view's options and background, and
//! where each item's icon sits.
//!
//! The file is a buddy allocator holding a B-tree of records. Every number
//! is big-endian.
//!
//! - **The header**, at the start of the file: `00 00 00 01`, the magic
//!   `Bud1`, the root block's offset, its size and its offset again, and 16
//!   bytes Finder does not read back. Every offset in the allocator counts
//!   from the file's fourth byte, so the 36-byte header covers offsets
//!   -4 to 32.
//! - **Blocks** have power-of-two sizes and sit at a multiple of their
//!   size. A block's address is its offset with its size's log2 in the low
//!   5 bits.
//! - **The root block** lists every block's address (padded to a multiple
//!   of 256 entries), then a table of contents naming the `DSDB` block, then
//!   the allocator's free list: for each size from 2^0 to 2^31, the offsets
//!   of the free blocks of that size.
//! - **The `DSDB` block** gives the B-tree's root node, its number of
//!   internal levels, of records and of nodes, and its page size.
//! - **A node** is a pointer (0 in a leaf; in an internal node the last
//!   child), a count, and the records (in an internal node, each after its
//!   left child's block number).
//! - **A record** is the item's file name (its length in UTF-16 units, then
//!   the units), a four-character code saying what it holds, a
//!   four-character type and the value.
//!
//! The layout written here is the smallest one that holds a handful of
//! records: the header, the `DSDB` block at offset 32, the root block at
//! 2048 and one leaf node, a 4096-byte page, at 4096. A disk image's
//! `.DS_Store` is read-only once the image is converted, so Finder never
//! needs the free list, but it is written in full, consistent with the
//! blocks in use, as Finder would write it.

use crate::bplist;

/// A record's value, by its type.
#[derive(Debug, Clone, PartialEq)]
pub enum Data {
    /// `long`: a 32-bit integer.
    Long(u32),
    /// `bool`: one byte.
    Bool(bool),
    /// `type`: a four-character code.
    Type([u8; 4]),
    /// `blob`: a length and bytes.
    Blob(Vec<u8>),
    /// `ustr`: a length in UTF-16 units and the units.
    Ustr(String),
}

/// One record: what `code` says about the item `name` (`.` for the folder
/// itself).
#[derive(Debug, Clone, PartialEq)]
pub struct Record {
    /// The item's file name.
    pub name: String,
    /// What the record holds, such as `Iloc` (the icon's position).
    pub code: [u8; 4],
    /// The value.
    pub data: Data,
}

impl Record {
    /// A record of `code` for `name`.
    pub fn new(name: &str, code: &[u8; 4], data: Data) -> Self {
        Self {
            name: name.to_string(),
            code: *code,
            data,
        }
    }

    /// The order Finder keeps records in: by name, ignoring case, then by
    /// code.
    fn key(&self) -> (String, [u8; 4]) {
        (self.name.to_lowercase(), self.code)
    }
}

/// An `Iloc` record's value: an icon's centre, `x` and `y` in points from
/// the window's top left, then a fixed tail.
pub fn icon_location(x: u32, y: u32) -> Data {
    let mut blob = Vec::with_capacity(16);
    blob.extend_from_slice(&x.to_be_bytes());
    blob.extend_from_slice(&y.to_be_bytes());
    blob.extend_from_slice(&[0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0, 0]);
    Data::Blob(blob)
}

/// An `Iloc` value's position.
pub fn read_icon_location(data: &Data) -> Option<(u32, u32)> {
    match data {
        Data::Blob(blob) if blob.len() >= 8 => Some((be32(blob, 0)?, be32(blob, 4)?)),
        _ => None,
    }
}

/// A `blob` record holding a binary property list.
pub fn plist(value: &bplist::Value) -> Result<Data, String> {
    bplist::write(value).map(Data::Blob)
}

/// The page size of the B-tree's nodes.
const PAGE: usize = 4096;
/// The 16 header bytes Finder does not read back, as Finder writes them.
const HEADER_TAIL: [u8; 16] = [
    0x00, 0x00, 0x10, 0x0C, 0x00, 0x00, 0x00, 0x87, 0x00, 0x00, 0x20, 0x0B, 0x00, 0x00, 0x00, 0x00,
];
/// Where each block sits, and its size's log2: the root block, the `DSDB`
/// block and the one leaf node, as blocks 0, 1 and 2.
const ROOT: (u32, u32) = (2048, 11);
const DSDB: (u32, u32) = (32, 5);
const LEAF: (u32, u32) = (4096, 12);

/// A block's address: its offset with its size's log2 in the low 5 bits.
fn address((offset, log2): (u32, u32)) -> u32 {
    offset | log2
}

/// The free list for the blocks above, the header's 32 bytes included:
/// for each size 2^n, the offsets of the free blocks of that size. Every
/// space not in use is one buddy, as large as its alignment allows.
fn free_list() -> Vec<Vec<u32>> {
    let used = [(0, 5), DSDB, ROOT, LEAF];
    (0..32u32)
        .map(|n| {
            if n < 6 || n == 31 {
                return Vec::new();
            }
            // The buddy of size 2^n that starts at 2^n is free unless a
            // block in use lies inside it.
            let start = 1u32 << n;
            let end = start.saturating_mul(2);
            let in_use = used
                .iter()
                .any(|&(offset, _)| offset >= start && offset < end);
            if in_use { Vec::new() } else { vec![start] }
        })
        .collect()
}

/// Writes a `.DS_Store` holding `records`, in Finder's order.
pub fn write(records: &[Record]) -> Result<Vec<u8>, String> {
    let mut sorted = records.to_vec();
    sorted.sort_by_key(Record::key);

    let mut leaf = Vec::with_capacity(PAGE);
    leaf.extend_from_slice(&0u32.to_be_bytes()); // a leaf
    leaf.extend_from_slice(&(sorted.len() as u32).to_be_bytes());
    for record in &sorted {
        write_record(&mut leaf, record);
    }
    if leaf.len() > PAGE {
        return Err(format!(
            "{} records need {} bytes, more than one {PAGE}-byte node",
            sorted.len(),
            leaf.len()
        ));
    }

    let mut dsdb = Vec::with_capacity(20);
    for n in [2, 0, sorted.len() as u32, 1, PAGE as u32] {
        dsdb.extend_from_slice(&n.to_be_bytes());
    }

    let mut root = Vec::with_capacity(1 << ROOT.1);
    root.extend_from_slice(&3u32.to_be_bytes()); // the number of blocks
    root.extend_from_slice(&0u32.to_be_bytes());
    for block in [ROOT, DSDB, LEAF] {
        root.extend_from_slice(&address(block).to_be_bytes());
    }
    root.resize(8 + 256 * 4, 0);
    root.extend_from_slice(&1u32.to_be_bytes()); // the table of contents
    root.push(4);
    root.extend_from_slice(b"DSDB");
    root.extend_from_slice(&1u32.to_be_bytes());
    for free in free_list() {
        root.extend_from_slice(&(free.len() as u32).to_be_bytes());
        free.iter()
            .for_each(|offset| root.extend_from_slice(&offset.to_be_bytes()));
    }

    let mut file = vec![0; 4 + (LEAF.0 as usize) + (1 << LEAF.1)];
    file[..4].copy_from_slice(&1u32.to_be_bytes());
    file[4..8].copy_from_slice(b"Bud1");
    file[8..12].copy_from_slice(&ROOT.0.to_be_bytes());
    file[12..16].copy_from_slice(&(1u32 << ROOT.1).to_be_bytes());
    file[16..20].copy_from_slice(&ROOT.0.to_be_bytes());
    file[20..36].copy_from_slice(&HEADER_TAIL);
    for ((offset, _), block) in [(DSDB, &dsdb), (ROOT, &root), (LEAF, &leaf)] {
        let at = 4 + offset as usize;
        file[at..at + block.len()].copy_from_slice(block);
    }
    Ok(file)
}

fn write_record(out: &mut Vec<u8>, record: &Record) {
    write_utf16(out, &record.name);
    out.extend_from_slice(&record.code);
    match &record.data {
        Data::Long(n) => {
            out.extend_from_slice(b"long");
            out.extend_from_slice(&n.to_be_bytes());
        }
        Data::Bool(b) => {
            out.extend_from_slice(b"bool");
            out.push(u8::from(*b));
        }
        Data::Type(code) => {
            out.extend_from_slice(b"type");
            out.extend_from_slice(code);
        }
        Data::Blob(blob) => {
            out.extend_from_slice(b"blob");
            out.extend_from_slice(&(blob.len() as u32).to_be_bytes());
            out.extend_from_slice(blob);
        }
        Data::Ustr(s) => {
            out.extend_from_slice(b"ustr");
            write_utf16(out, s);
        }
    }
}

/// A length in UTF-16 units, then the units.
fn write_utf16(out: &mut Vec<u8>, s: &str) {
    let units: Vec<u16> = s.encode_utf16().collect();
    out.extend_from_slice(&(units.len() as u32).to_be_bytes());
    units
        .iter()
        .for_each(|u| out.extend_from_slice(&u.to_be_bytes()));
}

fn be32(bytes: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_be_bytes(bytes.get(at..at + 4)?.try_into().ok()?))
}

/// Reads every record of a `.DS_Store`, in the file's order.
pub fn read(file: &[u8]) -> Result<Vec<Record>, String> {
    let bad = |what: &str| format!("not a valid .DS_Store: {what}");
    if file.get(..8) != Some(b"\0\0\0\x01Bud1".as_slice()) {
        return Err(bad("no Bud1 header"));
    }
    // Every offset counts from the file's fourth byte.
    let data = &file[4..];
    let root_offset = be32(data, 4).ok_or_else(|| bad("no root block"))? as usize;
    let root_size = be32(data, 8).ok_or_else(|| bad("no root block"))? as usize;
    let root = data
        .get(root_offset..root_offset.saturating_add(root_size))
        .ok_or_else(|| bad("the root block runs past the end"))?;

    let count = be32(root, 0).ok_or_else(|| bad("no block count"))? as usize;
    let addresses = (0..count)
        .map(|i| be32(root, 8 + 4 * i).ok_or_else(|| bad("a block address")))
        .collect::<Result<Vec<_>, _>>()?;
    let block = |id: u32| -> Result<&[u8], String> {
        let address = *addresses
            .get(id as usize)
            .ok_or_else(|| bad("no such block"))?;
        let (offset, size) = ((address & !0x1F) as usize, 1usize << (address & 0x1F));
        data.get(offset..offset.saturating_add(size))
            .ok_or_else(|| bad("a block runs past the end"))
    };

    // The table of contents, after the addresses padded to 256 entries.
    let mut at = 8 + 4 * count.div_ceil(256).max(1) * 256;
    let entries = be32(root, at).ok_or_else(|| bad("no table of contents"))?;
    at += 4;
    let mut dsdb = None;
    for _ in 0..entries {
        let len = usize::from(*root.get(at).ok_or_else(|| bad("a contents entry"))?);
        let name = root
            .get(at + 1..at + 1 + len)
            .ok_or_else(|| bad("a contents entry"))?;
        let value = be32(root, at + 1 + len).ok_or_else(|| bad("a contents entry"))?;
        if name == b"DSDB" {
            dsdb = Some(value);
        }
        at += 1 + len + 4;
    }
    let dsdb = block(dsdb.ok_or_else(|| bad("no DSDB"))?)?;
    let root_node = be32(dsdb, 0).ok_or_else(|| bad("no B-tree"))?;
    let expected = be32(dsdb, 8).ok_or_else(|| bad("no B-tree"))? as usize;

    let mut records = Vec::with_capacity(expected);
    read_node(&block, root_node, &mut records, 0)?;
    if records.len() != expected {
        return Err(bad(&format!(
            "{} records, where the B-tree says {expected}",
            records.len()
        )));
    }
    Ok(records)
}

/// Reads the records of node `id` and its children into `records`, in
/// order; `depth` bounds the recursion.
fn read_node<'a>(
    block: &dyn Fn(u32) -> Result<&'a [u8], String>,
    id: u32,
    records: &mut Vec<Record>,
    depth: usize,
) -> Result<(), String> {
    if depth > 16 {
        return Err("a .DS_Store B-tree too deep".into());
    }
    let node = block(id)?;
    let short = || "a .DS_Store node runs past its block".to_string();
    let last_child = be32(node, 0).ok_or_else(short)?;
    let count = be32(node, 4).ok_or_else(short)?;
    let mut at = 8;
    for _ in 0..count {
        if last_child != 0 {
            let child = be32(node, at).ok_or_else(short)?;
            read_node(block, child, records, depth + 1)?;
            at += 4;
        }
        let (record, len) = read_record(&node[at..]).ok_or_else(short)?;
        records.push(record);
        at += len;
    }
    if last_child != 0 {
        read_node(block, last_child, records, depth + 1)?;
    }
    Ok(())
}

/// One record at the start of `bytes`, and its length.
fn read_record(bytes: &[u8]) -> Option<(Record, usize)> {
    let (name, mut at) = read_utf16(bytes, 0)?;
    let code: [u8; 4] = bytes.get(at..at + 4)?.try_into().ok()?;
    let kind: [u8; 4] = bytes.get(at + 4..at + 8)?.try_into().ok()?;
    at += 8;
    let data = match &kind {
        b"long" | b"shor" => {
            at += 4;
            Data::Long(be32(bytes, at - 4)?)
        }
        b"bool" => {
            at += 1;
            Data::Bool(*bytes.get(at - 1)? != 0)
        }
        b"type" => {
            at += 4;
            Data::Type(bytes.get(at - 4..at)?.try_into().ok()?)
        }
        b"blob" => {
            let len = be32(bytes, at)? as usize;
            at += 4 + len;
            Data::Blob(bytes.get(at - len..at)?.to_vec())
        }
        b"ustr" => {
            let (s, end) = read_utf16(bytes, at)?;
            at = end;
            Data::Ustr(s)
        }
        b"comp" | b"dutc" => {
            at += 8;
            Data::Blob(bytes.get(at - 8..at)?.to_vec())
        }
        _ => return None,
    };
    Some((Record { name, code, data }, at))
}

/// A length in UTF-16 units and the units, at `at`; and where they end.
fn read_utf16(bytes: &[u8], at: usize) -> Option<(String, usize)> {
    let len = be32(bytes, at)? as usize;
    let end = at + 4 + len.checked_mul(2)?;
    let units: Vec<u16> = bytes
        .get(at + 4..end)?
        .chunks(2)
        .map(|c| u16::from_be_bytes([c[0], c[1]]))
        .collect();
    Some((String::from_utf16_lossy(&units), end))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn records() -> Vec<Record> {
        vec![
            Record::new("Sigil Edit.app", b"Iloc", icon_location(160, 180)),
            Record::new("Applications", b"Iloc", icon_location(480, 180)),
            Record::new(".", b"vSrn", Data::Long(1)),
            Record::new(".", b"icvl", Data::Type(*b"icnv")),
            Record::new(".", b"bwsp", Data::Blob(vec![1, 2, 3])),
            Record::new("é", b"ustr", Data::Ustr("Édit".into())),
            Record::new("b", b"bool", Data::Bool(true)),
        ]
    }

    #[test]
    fn starts_with_the_bud1_header() {
        let file = write(&records()).unwrap();
        assert_eq!(&file[..8], b"\0\0\0\x01Bud1");
        assert_eq!(be32(&file, 8), Some(2048), "the root block's offset");
        assert_eq!(be32(&file, 12), Some(2048), "the root block's size");
        assert_eq!(be32(&file, 16), Some(2048), "the offset again");
        assert_eq!(file.len(), 4 + 8192, "the leaf node ends the file");
    }

    #[test]
    fn the_blocks_are_aligned_to_their_size_and_do_not_overlap() {
        let blocks = [(0, 5), DSDB, ROOT, LEAF];
        for (offset, log2) in blocks {
            assert_eq!(offset % (1 << log2), 0, "{offset} is aligned");
        }
        for (i, a) in blocks.iter().enumerate() {
            for b in &blocks[i + 1..] {
                let (a0, a1) = (a.0, a.0 + (1 << a.1));
                let (b0, b1) = (b.0, b.0 + (1 << b.1));
                assert!(a1 <= b0 || b1 <= a0, "{a:?} and {b:?} overlap");
            }
        }
    }

    #[test]
    fn the_free_list_covers_the_rest_of_the_space_once() {
        let free = free_list();
        assert_eq!(free.len(), 32);
        let mut spans: Vec<(u64, u64)> = free
            .iter()
            .enumerate()
            .flat_map(|(n, offsets)| offsets.iter().map(move |&o| (u64::from(o), 1u64 << n)))
            .collect();
        for (offset, log2) in [(0, 5), DSDB, ROOT, LEAF] {
            spans.push((u64::from(offset), 1 << log2));
        }
        spans.sort();
        let mut end = 0;
        for (offset, size) in spans {
            assert_eq!(offset, end, "no gap and no overlap at {offset}");
            assert_eq!(offset % size, 0, "the block at {offset} is aligned");
            end = offset + size;
        }
        assert_eq!(end, 1 << 31, "the whole space");
    }

    #[test]
    fn round_trips_the_records_in_finders_order() {
        let file = write(&records()).unwrap();
        let read = read(&file).unwrap();
        let names: Vec<_> = read
            .iter()
            .map(|r| format!("{} {}", r.name, String::from_utf8_lossy(&r.code)))
            .collect();
        assert_eq!(
            names,
            [
                ". bwsp",
                ". icvl",
                ". vSrn",
                "Applications Iloc",
                "b bool",
                "Sigil Edit.app Iloc",
                "é ustr",
            ]
        );
        let mut expected = records();
        expected.sort_by_key(Record::key);
        assert_eq!(read, expected);
    }

    #[test]
    fn an_icon_location_is_16_bytes_with_its_position() {
        let data = icon_location(160, 180);
        let Data::Blob(blob) = &data else {
            panic!("a blob")
        };
        assert_eq!(blob.len(), 16);
        assert_eq!(read_icon_location(&data), Some((160, 180)));
        assert_eq!(read_icon_location(&Data::Long(1)), None);
    }

    #[test]
    fn too_many_records_for_one_node_is_an_error() {
        let many: Vec<_> = (0..100)
            .map(|i| Record::new(&format!("item {i}"), b"Iloc", icon_location(i, i)))
            .collect();
        assert!(write(&many).is_err());
    }

    #[test]
    fn rejects_what_is_not_a_ds_store() {
        assert!(read(b"").is_err());
        assert!(read(&[0; 64]).is_err());
        let mut file = write(&records()).unwrap();
        // The B-tree's record count, in the DSDB block at offset 32.
        file[4 + 32 + 11] += 1;
        assert!(read(&file).is_err());
        file.truncate(5000);
        assert!(read(&file).is_err(), "the leaf node is cut short");
    }

    #[test]
    fn reads_an_internal_node() {
        // A tree of one internal node whose record sits between two leaves.
        let mut file = write(&records()[..1]).unwrap();
        let data = &mut file[4..];
        let leaf = |records: &[Record]| {
            let mut node = 0u32.to_be_bytes().to_vec();
            node.extend_from_slice(&(records.len() as u32).to_be_bytes());
            records.iter().for_each(|r| write_record(&mut node, r));
            node
        };
        let left = leaf(&[Record::new("a", b"vSrn", Data::Long(1))]);
        let right = leaf(&[Record::new("c", b"vSrn", Data::Long(3))]);
        let mut internal = 3u32.to_be_bytes().to_vec(); // the last child
        internal.extend_from_slice(&1u32.to_be_bytes());
        internal.extend_from_slice(&4u32.to_be_bytes()); // the first child
        write_record(&mut internal, &Record::new("b", b"vSrn", Data::Long(2)));
        // Blocks 2, 3 and 4: the internal node and the two leaves, in the
        // leaf's page, 1024 bytes each.
        for (i, node) in [&internal, &right, &left].into_iter().enumerate() {
            let at = 4096 + 1024 * i;
            data[at..at + node.len()].copy_from_slice(node);
        }
        let root = 2048;
        data[root..root + 4].copy_from_slice(&5u32.to_be_bytes());
        for (i, offset) in [4096u32, 5120, 6144].into_iter().enumerate() {
            let at = root + 16 + 4 * i;
            data[at..at + 4].copy_from_slice(&(offset | 10).to_be_bytes());
        }
        data[32 + 8..32 + 12].copy_from_slice(&3u32.to_be_bytes()); // records
        let names: Vec<_> = read(&file).unwrap().into_iter().map(|r| r.name).collect();
        assert_eq!(names, ["a", "b", "c"]);
    }
}
