// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Binary property lists (`bplist00`), as far as the `.DS_Store` needs
//! them: Finder keeps a window's settings (`bwsp`) and its icon view's
//! options (`icvp`) as a binary property list holding one dictionary.
//!
//! The format: the magic `bplist00`, the objects one after another, a table
//! of each object's offset, and a 32-byte trailer giving the width of an
//! offset and of an object reference, the number of objects, the top
//! object and where the offset table starts. Every number is big-endian. An
//! object starts with a marker byte: its type in the high nibble and, for
//! the variable-length types, its length in the low one (`0xF` when the
//! length follows as an integer object).

/// A property list value.
#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    /// A boolean.
    Bool(bool),
    /// An integer.
    Int(i64),
    /// A double.
    Real(f64),
    /// A string.
    String(String),
    /// Raw bytes.
    Data(Vec<u8>),
    /// A dictionary with string keys, in the order given.
    Dict(Vec<(String, Value)>),
}

impl Value {
    /// The value at `key`, when this is a dictionary that has it.
    pub fn get(&self, key: &str) -> Option<&Value> {
        match self {
            Value::Dict(entries) => entries.iter().find(|(k, _)| k == key).map(|(_, v)| v),
            _ => None,
        }
    }
}

/// The magic that starts every binary property list.
const MAGIC: &[u8; 8] = b"bplist00";

/// The objects of `value`, flattened: each dictionary is followed by its
/// keys and then its values, which refer to each other by index.
struct Flattened {
    objects: Vec<Vec<u8>>,
}

impl Flattened {
    /// Adds `value` and everything in it, and returns its index. References
    /// are one byte wide, so there can be at most 256 objects.
    fn add(&mut self, value: &Value) -> Result<u8, String> {
        let index = self.reserve()?;
        let bytes = match value {
            Value::Bool(false) => vec![0x08],
            Value::Bool(true) => vec![0x09],
            Value::Int(n) => int_object(*n),
            Value::Real(x) => {
                let mut bytes = vec![0x23];
                bytes.extend_from_slice(&x.to_be_bytes());
                bytes
            }
            Value::String(s) if s.is_ascii() => {
                let mut bytes = marker(0x5, s.len());
                bytes.extend_from_slice(s.as_bytes());
                bytes
            }
            Value::String(s) => {
                let units: Vec<u16> = s.encode_utf16().collect();
                let mut bytes = marker(0x6, units.len());
                units
                    .iter()
                    .for_each(|u| bytes.extend_from_slice(&u.to_be_bytes()));
                bytes
            }
            Value::Data(data) => {
                let mut bytes = marker(0x4, data.len());
                bytes.extend_from_slice(data);
                bytes
            }
            Value::Dict(entries) => {
                let keys = entries
                    .iter()
                    .map(|(k, _)| self.add(&Value::String(k.clone())))
                    .collect::<Result<Vec<_>, _>>()?;
                let values = entries
                    .iter()
                    .map(|(_, v)| self.add(v))
                    .collect::<Result<Vec<_>, _>>()?;
                let mut bytes = marker(0xD, entries.len());
                bytes.extend(keys);
                bytes.extend(values);
                bytes
            }
        };
        self.objects[usize::from(index)] = bytes;
        Ok(index)
    }

    /// A place for the next object, filled in once its contents are known.
    fn reserve(&mut self) -> Result<u8, String> {
        let index = u8::try_from(self.objects.len())
            .map_err(|_| "a property list of more than 256 objects".to_string())?;
        self.objects.push(Vec::new());
        Ok(index)
    }
}

/// A marker byte of type `kind` and length `len`, with the length as an
/// integer object after it when it does not fit in the low nibble.
fn marker(kind: u8, len: usize) -> Vec<u8> {
    if len < 0xF {
        vec![kind << 4 | len as u8]
    } else {
        let mut bytes = vec![kind << 4 | 0xF];
        bytes.extend(int_object(len as i64));
        bytes
    }
}

/// An integer object, in the fewest bytes: 1, 2 or 4 unsigned, or 8 signed.
fn int_object(n: i64) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(9);
    if let Ok(n) = u8::try_from(n) {
        bytes.push(0x10);
        bytes.push(n);
    } else if let Ok(n) = u16::try_from(n) {
        bytes.push(0x11);
        bytes.extend_from_slice(&n.to_be_bytes());
    } else if let Ok(n) = u32::try_from(n) {
        bytes.push(0x12);
        bytes.extend_from_slice(&n.to_be_bytes());
    } else {
        bytes.push(0x13);
        bytes.extend_from_slice(&n.to_be_bytes());
    }
    bytes
}

/// `value` as a binary property list, with `value` its top object.
pub fn write(value: &Value) -> Result<Vec<u8>, String> {
    let mut flat = Flattened {
        objects: Vec::new(),
    };
    flat.add(value)?;

    let mut bytes = MAGIC.to_vec();
    let mut offsets = Vec::with_capacity(flat.objects.len());
    for object in &flat.objects {
        offsets.push(bytes.len());
        bytes.extend_from_slice(object);
    }
    let table = bytes.len();
    let offset_size: u8 = if table <= 0xFF {
        1
    } else if table <= 0xFFFF {
        2
    } else {
        4
    };
    for offset in offsets {
        let be = (offset as u32).to_be_bytes();
        bytes.extend_from_slice(&be[4 - usize::from(offset_size)..]);
    }
    bytes.extend_from_slice(&[0; 6]);
    bytes.push(offset_size);
    bytes.push(1); // object reference size
    bytes.extend_from_slice(&(flat.objects.len() as u64).to_be_bytes());
    bytes.extend_from_slice(&0u64.to_be_bytes()); // top object
    bytes.extend_from_slice(&(table as u64).to_be_bytes());
    Ok(bytes)
}

/// Reads a binary property list's top object.
pub fn read(bytes: &[u8]) -> Result<Value, String> {
    if bytes.len() < MAGIC.len() + 32 || !bytes.starts_with(MAGIC) {
        return Err("not a binary property list".into());
    }
    let trailer = &bytes[bytes.len() - 32..];
    let reader = Reader {
        bytes,
        offset_size: usize::from(trailer[6]),
        ref_size: usize::from(trailer[7]),
        count: be_uint(&trailer[8..16]) as usize,
        table: be_uint(&trailer[24..32]) as usize,
    };
    let top = be_uint(&trailer[16..24]) as usize;
    reader.object(top, 0)
}

/// A big-endian unsigned integer of up to 8 bytes.
fn be_uint(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0, |n, &b| n << 8 | u64::from(b))
}

struct Reader<'a> {
    bytes: &'a [u8],
    offset_size: usize,
    ref_size: usize,
    count: usize,
    table: usize,
}

impl Reader<'_> {
    fn slice(&self, at: usize, len: usize) -> Result<&[u8], String> {
        self.bytes
            .get(at..at.checked_add(len).ok_or("an object runs past the end")?)
            .ok_or_else(|| "an object runs past the end".to_string())
    }

    /// The object at `index`; `depth` bounds the nesting.
    fn object(&self, index: usize, depth: usize) -> Result<Value, String> {
        if index >= self.count || depth > 8 {
            return Err(format!("no object {index}"));
        }
        let at =
            be_uint(self.slice(self.table + index * self.offset_size, self.offset_size)?) as usize;
        let marker = *self.slice(at, 1)?.first().unwrap_or(&0);
        let (kind, low) = (marker >> 4, marker & 0xF);
        // The length of a variable-length object, and where its contents start.
        let length = || -> Result<(usize, usize), String> {
            if low < 0xF {
                return Ok((usize::from(low), at + 1));
            }
            let int = *self.slice(at + 1, 1)?.first().unwrap_or(&0);
            let width = 1usize << (int & 0xF);
            Ok((be_uint(self.slice(at + 2, width)?) as usize, at + 2 + width))
        };
        match (kind, low) {
            (0x0, 0x8) => Ok(Value::Bool(false)),
            (0x0, 0x9) => Ok(Value::Bool(true)),
            (0x1, width) => {
                let width = 1usize << width;
                let raw = be_uint(self.slice(at + 1, width)?);
                Ok(Value::Int(raw as i64))
            }
            (0x2, 0x3) => {
                let raw: [u8; 8] = self.slice(at + 1, 8)?.try_into().unwrap_or_default();
                Ok(Value::Real(f64::from_be_bytes(raw)))
            }
            (0x2, 0x2) => {
                let raw: [u8; 4] = self.slice(at + 1, 4)?.try_into().unwrap_or_default();
                Ok(Value::Real(f64::from(f32::from_be_bytes(raw))))
            }
            (0x4, _) => {
                let (len, start) = length()?;
                Ok(Value::Data(self.slice(start, len)?.to_vec()))
            }
            (0x5, _) => {
                let (len, start) = length()?;
                Ok(Value::String(
                    String::from_utf8_lossy(self.slice(start, len)?).into_owned(),
                ))
            }
            (0x6, _) => {
                let (len, start) = length()?;
                let units: Vec<u16> = self
                    .slice(start, len * 2)?
                    .chunks(2)
                    .map(|c| u16::from_be_bytes([c[0], c[1]]))
                    .collect();
                Ok(Value::String(String::from_utf16_lossy(&units)))
            }
            (0xD, _) => {
                let (len, start) = length()?;
                let reference = |i: usize| -> Result<usize, String> {
                    Ok(be_uint(self.slice(start + i * self.ref_size, self.ref_size)?) as usize)
                };
                let mut entries = Vec::with_capacity(len);
                for i in 0..len {
                    let key = match self.object(reference(i)?, depth + 1)? {
                        Value::String(key) => key,
                        other => return Err(format!("a dictionary key {other:?}")),
                    };
                    let value = self.object(reference(len + i)?, depth + 1)?;
                    entries.push((key, value));
                }
                Ok(Value::Dict(entries))
            }
            _ => Err(format!("an object of marker {marker:#04x}")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Value {
        Value::Dict(vec![
            ("ShowToolbar".into(), Value::Bool(false)),
            ("ShowSidebar".into(), Value::Bool(true)),
            ("iconSize".into(), Value::Real(128.0)),
            ("small".into(), Value::Int(1)),
            ("medium".into(), Value::Int(300)),
            ("large".into(), Value::Int(70_000)),
            ("huge".into(), Value::Int(1 << 40)),
            ("negative".into(), Value::Int(-2)),
            ("arrangeBy".into(), Value::String("none".into())),
            (
                "WindowBounds".into(),
                Value::String("{{200, 120}, {640, 400}}".into()),
            ),
            ("unicode".into(), Value::String("Sigil Édit".into())),
            ("data".into(), Value::Data((0..=200).collect())),
            (
                "nested".into(),
                Value::Dict(vec![("empty".into(), Value::Data(Vec::new()))]),
            ),
        ])
    }

    #[test]
    fn round_trips_every_type() {
        let value = sample();
        let bytes = write(&value).unwrap();
        assert!(bytes.starts_with(b"bplist00"));
        assert_eq!(read(&bytes).unwrap(), value);
    }

    #[test]
    fn the_trailer_describes_the_file() {
        let bytes = write(&sample()).unwrap();
        let trailer = &bytes[bytes.len() - 32..];
        assert_eq!(&trailer[..6], &[0; 6]);
        let (offset_size, ref_size) = (usize::from(trailer[6]), trailer[7]);
        assert_eq!(ref_size, 1);
        let count = be_uint(&trailer[8..16]) as usize;
        assert_eq!(be_uint(&trailer[16..24]), 0, "the top object is the first");
        let table = be_uint(&trailer[24..32]) as usize;
        assert_eq!(
            table + count * offset_size + 32,
            bytes.len(),
            "the offset table sits just before the trailer"
        );
        // The first object, the dictionary, follows the magic.
        assert_eq!(be_uint(&bytes[table..table + offset_size]), 8);
    }

    #[test]
    fn short_strings_keep_the_length_in_the_marker() {
        let bytes = write(&Value::String("none".into())).unwrap();
        assert_eq!(&bytes[8..13], b"\x54none");
        let long = "a".repeat(20);
        let bytes = write(&Value::String(long.clone())).unwrap();
        assert_eq!(&bytes[8..11], &[0x5F, 0x10, 20]);
        assert_eq!(read(&bytes).unwrap(), Value::String(long));
    }

    #[test]
    fn get_finds_a_key_in_a_dictionary_only() {
        let value = sample();
        assert_eq!(value.get("iconSize"), Some(&Value::Real(128.0)));
        assert_eq!(value.get("missing"), None);
        assert_eq!(Value::Bool(true).get("iconSize"), None);
    }

    #[test]
    fn rejects_what_is_not_a_property_list() {
        assert!(read(b"").is_err());
        assert!(read(&[0; 64]).is_err());
        let mut bytes = write(&sample()).unwrap();
        let len = bytes.len();
        bytes[len - 9] = 0xFF; // the top object is now one that does not exist
        assert!(read(&bytes).is_err());
    }

    #[test]
    fn more_than_256_objects_is_an_error() {
        let entries = (0..200).map(|i| (format!("k{i}"), Value::Int(i))).collect();
        assert!(write(&Value::Dict(entries)).is_err());
    }
}
