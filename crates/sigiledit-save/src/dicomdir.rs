// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! *Rebuild DICOMDIR* (requirement 6.5): a new DICOMDIR for the files of
//! the folder a DICOMDIR was opened from, as they will be written, so that
//! after a save in place that changed UIDs it matches them again.
//!
//! [`build_dicomdir`] writes a Part 10 file of the Media Storage Directory
//! Storage SOP class (PS3.10 8, PS3.3 F.3), in Explicit VR Little Endian:
//! one PATIENT record per Patient ID, one STUDY record per Study Instance
//! UID under it, one SERIES record per Series Instance UID under that, and
//! one IMAGE record per file, each with the keys taken from the file's own
//! tags. The records are in one Directory Record Sequence, each followed by
//! its lower-level records, linked by *Offset of the Next Directory Record*
//! and *Offset of Referenced Lower-Level Directory Entity*, each the offset
//! of a record's item from the first byte of the file.
//!
//! The DICOM writer writes a model exactly as it holds it and recomputes no
//! length, so the DICOMDIR is encoded here, where its lengths and offsets
//! are worked out. It is a pure function: nothing is written to disk here.

use sigiledit_dicom::{DicomFile, Value};

/// Media Storage Directory Storage: the SOP class of a DICOMDIR.
pub const MEDIA_STORAGE_DIRECTORY_STORAGE: &str = "1.2.840.10008.1.3.10";
/// SigilEdit's Implementation Class UID, in the File Meta Information of
/// the DICOMDIRs it writes.
pub const IMPLEMENTATION_CLASS_UID: &str = "2.25.49739561178154110721872454620340102271";
/// SigilEdit's Implementation Version Name.
pub const IMPLEMENTATION_VERSION_NAME: &str = "SIGILEDIT";
/// Explicit VR Little Endian, the DICOMDIR's transfer syntax.
const EXPLICIT_VR_LITTLE_ENDIAN: &str = "1.2.840.10008.1.2.1";

/// (0004,1220) Directory Record Sequence.
pub const DIRECTORY_RECORD_SEQUENCE: u32 = 0x0004_1220;
/// (0004,1200) Offset of the First Directory Record of the Root Directory
/// Entity.
pub const FIRST_RECORD: u32 = 0x0004_1200;
/// (0004,1202) Offset of the Last Directory Record of the Root Directory
/// Entity.
pub const LAST_RECORD: u32 = 0x0004_1202;
/// (0004,1400) Offset of the Next Directory Record.
pub const NEXT_RECORD: u32 = 0x0004_1400;
/// (0004,1420) Offset of Referenced Lower-Level Directory Entity.
pub const LOWER_LEVEL: u32 = 0x0004_1420;
/// (0004,1430) Directory Record Type.
pub const RECORD_TYPE: u32 = 0x0004_1430;
/// (0004,1500) Referenced File ID.
pub const REFERENCED_FILE_ID: u32 = 0x0004_1500;
/// (0004,1511) Referenced SOP Instance UID in File.
pub const REFERENCED_SOP_INSTANCE_UID: u32 = 0x0004_1511;

/// (0008,0005) Specific Character Set.
const SPECIFIC_CHARACTER_SET: u32 = 0x0008_0005;
/// (0008,0016) SOP Class UID.
const SOP_CLASS_UID: u32 = 0x0008_0016;
/// (0008,0018) SOP Instance UID.
const SOP_INSTANCE_UID: u32 = 0x0008_0018;
/// (0002,0010) Transfer Syntax UID.
const TRANSFER_SYNTAX_UID: u32 = 0x0002_0010;
/// (0010,0020) Patient ID.
const PATIENT_ID: u32 = 0x0010_0020;
/// (0020,000D) Study Instance UID.
const STUDY_INSTANCE_UID: u32 = 0x0020_000D;
/// (0020,000E) Series Instance UID.
const SERIES_INSTANCE_UID: u32 = 0x0020_000E;

/// One file a DICOMDIR lists: the file as it will be written, and its
/// Referenced File ID, the parts of its path from the DICOMDIR's folder.
#[derive(Clone, Copy, Debug)]
pub struct DicomdirSource<'a> {
    /// The file, its pending edits made.
    pub file: &'a DicomFile,
    /// Its path from the DICOMDIR's folder, one part per folder and its
    /// name last.
    pub path: &'a [String],
}

/// One element of a record: its tag, VR and value, padded to even length.
struct Field {
    tag: u32,
    vr: [u8; 2],
    value: Vec<u8>,
}

impl Field {
    fn new(tag: u32, vr: &[u8; 2], mut value: Vec<u8>) -> Self {
        if value.len() % 2 == 1 {
            value.push(if vr == b"UI" { 0 } else { b' ' });
        }
        Field {
            tag,
            vr: *vr,
            value,
        }
    }

    fn text(tag: u32, vr: &[u8; 2], text: &str) -> Self {
        Field::new(tag, vr, text.as_bytes().to_vec())
    }

    fn ul(tag: u32, value: u32) -> Self {
        Field::new(tag, b"UL", value.to_le_bytes().to_vec())
    }

    fn us(tag: u32, value: u16) -> Self {
        Field::new(tag, b"US", value.to_le_bytes().to_vec())
    }

    /// The element copied from `file`'s body, its bytes as stored; empty
    /// when the file lacks it.
    fn copied(file: &DicomFile, tag: u32, vr: &[u8; 2]) -> Self {
        let value = match file.body.get(tag).map(|element| &element.value) {
            Some(Value::Bytes(bytes)) => bytes.clone(),
            _ => Vec::new(),
        };
        Field::new(tag, vr, value)
    }

    /// The encoded length: header and value.
    fn len(&self) -> usize {
        header_len(&self.vr) + self.value.len()
    }

    fn write(&self, out: &mut Vec<u8>) {
        out.extend_from_slice(&((self.tag >> 16) as u16).to_le_bytes());
        out.extend_from_slice(&(self.tag as u16).to_le_bytes());
        out.extend_from_slice(&self.vr);
        if header_len(&self.vr) == 12 {
            out.extend_from_slice(&[0, 0]);
            out.extend_from_slice(&(self.value.len() as u32).to_le_bytes());
        } else {
            out.extend_from_slice(&(self.value.len() as u16).to_le_bytes());
        }
        out.extend_from_slice(&self.value);
    }
}

/// The length of an Explicit VR element header of `vr`.
fn header_len(vr: &[u8; 2]) -> usize {
    match vr {
        b"OB" | b"OW" | b"SQ" | b"UN" | b"UT" => 12,
        _ => 8,
    }
}

/// The text of `tag` in `data_set`, without padding.
fn text_of(file: &DicomFile, tag: u32, meta: bool) -> String {
    let data_set = if meta { &file.meta } else { &file.body };
    match data_set.get(tag).map(|element| &element.value) {
        Some(Value::Bytes(bytes)) => String::from_utf8_lossy(bytes)
            .trim_matches(|c| c == '\0' || c == ' ')
            .to_owned(),
        _ => String::new(),
    }
}

/// A directory record: its type, its keys and the records below it.
struct Record {
    kind: &'static str,
    keys: Vec<Field>,
    /// Its identity among its siblings: Patient ID, Study or Series UID.
    key: String,
    children: Vec<Record>,
}

impl Record {
    fn new(kind: &'static str, key: String, file: &DicomFile, keys: Vec<Field>) -> Self {
        let mut all = Vec::with_capacity(keys.len() + 1);
        if file.body.get(SPECIFIC_CHARACTER_SET).is_some() {
            all.push(Field::copied(file, SPECIFIC_CHARACTER_SET, b"CS"));
        }
        all.extend(keys);
        Record {
            kind,
            keys: all,
            key,
            children: Vec::new(),
        }
    }

    /// The child of `kind` keyed `key`, made from `file` with `keys` when
    /// there is none yet.
    fn child(
        &mut self,
        kind: &'static str,
        key: String,
        file: &DicomFile,
        keys: impl FnOnce() -> Vec<Field>,
    ) -> &mut Record {
        let index = match self.children.iter().position(|child| child.key == key) {
            Some(index) => index,
            None => {
                self.children.push(Record::new(kind, key, file, keys()));
                self.children.len() - 1
            }
        };
        &mut self.children[index]
    }

    /// The record's fields with its links, in tag order.
    fn fields(&self, next: u32, lower: u32) -> Vec<Field> {
        let mut fields = vec![
            Field::ul(NEXT_RECORD, next),
            Field::us(0x0004_1410, 0xFFFF),
            Field::ul(LOWER_LEVEL, lower),
            Field::text(RECORD_TYPE, b"CS", self.kind),
        ];
        fields.extend(self.keys.iter().map(|field| Field {
            tag: field.tag,
            vr: field.vr,
            value: field.value.clone(),
        }));
        fields.sort_by_key(|field| field.tag);
        fields
    }

    /// The length of its item: item header and fields. The links are of
    /// fixed length, so it does not depend on them.
    fn item_len(&self) -> usize {
        8 + self.fields(0, 0).iter().map(Field::len).sum::<usize>()
    }
}

/// The records of `files`: patients, then studies, series and images, each
/// level in the order first met.
fn tree(files: &[DicomdirSource]) -> Vec<Record> {
    let mut root = Record {
        kind: "",
        keys: Vec::new(),
        key: String::new(),
        children: Vec::new(),
    };
    for source in files {
        let file = source.file;
        let patient = root.child("PATIENT", text_of(file, PATIENT_ID, false), file, || {
            vec![
                Field::copied(file, 0x0010_0010, b"PN"),
                Field::copied(file, PATIENT_ID, b"LO"),
            ]
        });
        let study = patient.child(
            "STUDY",
            text_of(file, STUDY_INSTANCE_UID, false),
            file,
            || {
                vec![
                    Field::copied(file, 0x0008_0020, b"DA"),
                    Field::copied(file, 0x0008_0030, b"TM"),
                    Field::copied(file, 0x0008_0050, b"SH"),
                    Field::copied(file, 0x0008_1030, b"LO"),
                    Field::copied(file, STUDY_INSTANCE_UID, b"UI"),
                    Field::copied(file, 0x0020_0010, b"SH"),
                ]
            },
        );
        let series = study.child(
            "SERIES",
            text_of(file, SERIES_INSTANCE_UID, false),
            file,
            || {
                vec![
                    Field::copied(file, 0x0008_0060, b"CS"),
                    Field::copied(file, SERIES_INSTANCE_UID, b"UI"),
                    Field::copied(file, 0x0020_0011, b"IS"),
                ]
            },
        );
        let mut transfer = text_of(file, TRANSFER_SYNTAX_UID, true);
        if transfer.is_empty() {
            transfer = EXPLICIT_VR_LITTLE_ENDIAN.to_owned();
        }
        series.children.push(Record::new(
            "IMAGE",
            String::new(),
            file,
            vec![
                Field::text(REFERENCED_FILE_ID, b"CS", &source.path.join("\\")),
                Field::text(0x0004_1510, b"UI", &text_of(file, SOP_CLASS_UID, false)),
                Field::text(
                    REFERENCED_SOP_INSTANCE_UID,
                    b"UI",
                    &text_of(file, SOP_INSTANCE_UID, false),
                ),
                Field::text(0x0004_1512, b"UI", &transfer),
                Field::copied(file, 0x0020_0013, b"IS"),
            ],
        ));
    }
    root.children
}

/// The records in the order they are written, each with its parent's
/// place: every record followed by those below it.
fn flatten<'r>(
    records: &'r [Record],
    parent: Option<usize>,
    out: &mut Vec<(&'r Record, Option<usize>)>,
) {
    for record in records {
        let at = out.len();
        out.push((record, parent));
        flatten(&record.children, Some(at), out);
    }
}

/// A DICOMDIR listing `files`, as the bytes of its file, with
/// `instance_uid` as its own Media Storage SOP Instance UID: see the module
/// documentation. Each IMAGE record's Referenced SOP Instance UID, SOP Class
/// UID and Transfer Syntax are the file's own, as given: pass each file with
/// its pending edits made.
pub fn build_dicomdir(files: &[DicomdirSource], instance_uid: &str) -> Vec<u8> {
    let records = tree(files);
    let mut order = Vec::new();
    flatten(&records, None, &mut order);

    // The File Meta Information, its group length first.
    let meta_fields = vec![
        Field::new(0x0002_0001, b"OB", vec![0, 1]),
        Field::text(0x0002_0002, b"UI", MEDIA_STORAGE_DIRECTORY_STORAGE),
        Field::text(0x0002_0003, b"UI", instance_uid),
        Field::text(TRANSFER_SYNTAX_UID, b"UI", EXPLICIT_VR_LITTLE_ENDIAN),
        Field::text(0x0002_0012, b"UI", IMPLEMENTATION_CLASS_UID),
        Field::text(0x0002_0013, b"SH", IMPLEMENTATION_VERSION_NAME),
    ];
    let meta_len: usize = meta_fields.iter().map(Field::len).sum();
    let group_length = Field::ul(0x0002_0000, meta_len as u32);

    // Where each record's item starts, from the first byte of the file:
    // after the preamble, the meta, the four elements before the sequence
    // and the sequence's header.
    let before_body = 128 + 4 + group_length.len() + meta_len;
    let head = |first: u32, last: u32| {
        vec![
            Field::text(0x0004_1130, b"CS", ""),
            Field::ul(FIRST_RECORD, first),
            Field::ul(LAST_RECORD, last),
            Field::us(0x0004_1212, 0),
        ]
    };
    let head_len: usize = head(0, 0).iter().map(Field::len).sum();
    let mut at = before_body + head_len + 12;
    let mut offsets = Vec::with_capacity(order.len());
    for (record, _) in &order {
        offsets.push(at as u32);
        at += record.item_len();
    }
    // Each record's next sibling and first child, by place in `order`.
    let mut next = vec![0u32; order.len()];
    let mut lower = vec![0u32; order.len()];
    for (index, (_, parent)) in order.iter().enumerate() {
        if let Some(sibling) = (index + 1..order.len()).find(|&later| order[later].1 == *parent) {
            // The next record with the same parent: every record's parent
            // is a place in `order`, so a record of another parent never
            // matches.
            next[index] = offsets[sibling];
        }
        if let Some(parent) = parent
            && lower[*parent] == 0
        {
            lower[*parent] = offsets[index];
        }
    }
    let roots: Vec<usize> = (0..order.len()).filter(|&i| order[i].1.is_none()).collect();
    let first = roots.first().map_or(0, |&i| offsets[i]);
    let last = roots.last().map_or(0, |&i| offsets[i]);

    let mut items = Vec::new();
    for (index, (record, _)) in order.iter().enumerate() {
        let fields = record.fields(next[index], lower[index]);
        let len: usize = fields.iter().map(Field::len).sum();
        items.extend_from_slice(&0xFFFEu16.to_le_bytes());
        items.extend_from_slice(&0xE000u16.to_le_bytes());
        items.extend_from_slice(&(len as u32).to_le_bytes());
        for field in &fields {
            field.write(&mut items);
        }
    }

    let mut out = vec![0u8; 128];
    out.extend_from_slice(b"DICM");
    group_length.write(&mut out);
    for field in &meta_fields {
        field.write(&mut out);
    }
    for field in head(first, last) {
        field.write(&mut out);
    }
    Field {
        tag: DIRECTORY_RECORD_SEQUENCE,
        vr: *b"SQ",
        value: items,
    }
    .write(&mut out);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use sigiledit_dicom::{DataSet, Element, LoadMode, parse_bytes};

    fn corpus() -> Vec<(String, DicomFile)> {
        let corpus = test_corpus::generate(test_corpus::DEFAULT_SEED);
        corpus
            .files
            .iter()
            .filter(|f| {
                [
                    "good/ct-1.dcm",
                    "good/ct-2.dcm",
                    "good/rtstruct.dcm",
                    "good/rtplan.dcm",
                ]
                .contains(&f.name.as_str())
            })
            .map(|f| {
                let name = f.name.rsplit('/').next().unwrap().to_uppercase();
                (name, parse_bytes(&f.bytes, LoadMode::HeaderFirst).unwrap())
            })
            .collect()
    }

    fn ul(data_set: &DataSet, tag: u32) -> u32 {
        match &data_set.get(tag).unwrap().value {
            Value::Bytes(bytes) => u32::from_le_bytes(bytes[..4].try_into().unwrap()),
            other => panic!("{other:?}"),
        }
    }

    fn text(data_set: &DataSet, tag: u32) -> String {
        match data_set.get(tag).map(|e| &e.value) {
            Some(Value::Bytes(bytes)) => String::from_utf8_lossy(bytes)
                .trim_matches(|c| c == '\0' || c == ' ')
                .to_owned(),
            _ => String::new(),
        }
    }

    /// The records of a parsed DICOMDIR, each with the offset of its item.
    fn records(file: &DicomFile) -> Vec<(u64, &DataSet)> {
        let element: &Element = file.body.get(DIRECTORY_RECORD_SEQUENCE).unwrap();
        let Value::Sequence(sequence) = &element.value else {
            panic!("a sequence");
        };
        // The first element of each item is 8 bytes after the item's tag.
        sequence
            .items
            .iter()
            .map(|item| (item.data_set.elements[0].offset - 8, &item.data_set))
            .collect()
    }

    // @req-6.5 @unit: the DICOMDIR parses back with a patient, study,
    // series and image record tree from the files' own tags, linked by
    // offsets.
    #[test]
    fn the_records_and_their_offsets_parse_back() {
        let files = corpus();
        let paths: Vec<Vec<String>> = files
            .iter()
            .map(|(name, _)| vec!["DATA".into(), name.clone()])
            .collect();
        let sources: Vec<DicomdirSource> = files
            .iter()
            .zip(&paths)
            .map(|((_, file), path)| DicomdirSource { file, path })
            .collect();
        let bytes = build_dicomdir(&sources, "2.25.42");
        let dicomdir = parse_bytes(&bytes, LoadMode::Full).unwrap();
        assert_eq!(
            text(&dicomdir.meta, 0x0002_0002),
            MEDIA_STORAGE_DIRECTORY_STORAGE
        );
        assert_eq!(text(&dicomdir.meta, 0x0002_0003), "2.25.42");
        assert_eq!(
            ul(&dicomdir.meta, 0x0002_0000) as usize,
            dicomdir.meta.elements[1..]
                .iter()
                .map(|e| e.length.raw() as usize
                    + if e.vr == sigiledit_dicom::Vr::OB {
                        12
                    } else {
                        8
                    })
                .sum::<usize>()
        );
        let records = records(&dicomdir);
        let by_offset = |offset: u32| {
            records
                .iter()
                .find(|(at, _)| *at == u64::from(offset))
                .map(|(_, set)| *set)
                .unwrap_or_else(|| panic!("a record at {offset}"))
        };
        // Walk the tree from the root by the offsets alone.
        let siblings = |first: u32| {
            let mut out = Vec::new();
            let mut at = first;
            while at != 0 {
                let record = by_offset(at);
                out.push(record);
                at = ul(record, NEXT_RECORD);
            }
            out
        };
        let first = ul(&dicomdir.body, FIRST_RECORD);
        let patients = siblings(first);
        assert_eq!(patients.len(), 1);
        assert_eq!(text(patients[0], RECORD_TYPE), "PATIENT");
        assert_eq!(text(patients[0], PATIENT_ID), test_corpus::PATIENT_ID);
        assert_eq!(ul(&dicomdir.body, LAST_RECORD), first);
        let mut images = Vec::new();
        for study in siblings(ul(patients[0], LOWER_LEVEL)) {
            assert_eq!(text(study, RECORD_TYPE), "STUDY");
            for series in siblings(ul(study, LOWER_LEVEL)) {
                assert_eq!(text(series, RECORD_TYPE), "SERIES");
                let uid = text(series, SERIES_INSTANCE_UID);
                for image in siblings(ul(series, LOWER_LEVEL)) {
                    assert_eq!(text(image, RECORD_TYPE), "IMAGE");
                    assert_eq!(ul(image, LOWER_LEVEL), 0);
                    let sop = text(image, REFERENCED_SOP_INSTANCE_UID);
                    let (name, file) = files
                        .iter()
                        .find(|(_, f)| text(&f.body, SOP_INSTANCE_UID) == sop)
                        .unwrap();
                    assert_eq!(text(&file.body, SERIES_INSTANCE_UID), uid);
                    assert_eq!(
                        text(&file.body, STUDY_INSTANCE_UID),
                        text(study, STUDY_INSTANCE_UID)
                    );
                    assert_eq!(text(image, REFERENCED_FILE_ID), format!("DATA\\{name}"));
                    images.push(sop);
                }
            }
        }
        assert_eq!(images.len(), files.len());
        // Every record is reached, and the CT slices share one series.
        assert_eq!(records.len(), 1 + 1 + 3 + 4);
    }

    // @req-6.5 @unit: an empty DICOMDIR has no records.
    #[test]
    fn no_files_give_no_records() {
        let bytes = build_dicomdir(&[], "2.25.1");
        let dicomdir = parse_bytes(&bytes, LoadMode::Full).unwrap();
        assert_eq!(ul(&dicomdir.body, FIRST_RECORD), 0);
        assert!(records(&dicomdir).is_empty());
    }
}
