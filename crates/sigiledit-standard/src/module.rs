// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Module and macro tables with their includes expanded.
//!
//! The `modules` dataset keeps each `Include Table …` row as a row of its
//! own. [`ModuleIndex::expand`] replaces each include with the included
//! table's rows, placed under the sequence the include sits in, so a module
//! lists every attribute it holds with its full path of tags.

use std::collections::HashMap;

use crate::schema::{ModuleAttribute, ModuleRowKind};

/// An attribute of a module as it is found once includes are expanded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Location<'a> {
    /// The tags of the enclosing sequences from the module's top level,
    /// outermost first, through every include.
    pub path: Vec<&'a str>,
    /// The attribute's own row, in the table that defines it, with that
    /// table's label and `xml_id`.
    pub row: &'a ModuleAttribute,
    /// The labels of the macro tables included on the way to the row,
    /// outermost first. Empty for a row of the module's own table.
    pub via: Vec<&'a str>,
}

impl<'a> Location<'a> {
    /// The nesting depth of the attribute in the module.
    pub fn depth(&self) -> usize {
        self.path.len()
    }

    /// The tags from the module's top level to the attribute, the attribute
    /// last.
    pub fn full_path(&self) -> Vec<&'a str> {
        let mut full = self.path.clone();
        full.push(&self.row.tag);
        full
    }
}

/// The rows of a `modules` dataset, found by table.
#[derive(Debug, Clone)]
pub struct ModuleIndex<'a> {
    by_table: HashMap<&'a str, Vec<&'a ModuleAttribute>>,
}

impl<'a> ModuleIndex<'a> {
    /// An index of `rows`, which may be the bundled dataset or one being
    /// built by the extractor.
    pub fn new(rows: &'a [ModuleAttribute]) -> Self {
        let mut by_table: HashMap<&'a str, Vec<&'a ModuleAttribute>> = HashMap::new();
        for row in rows {
            by_table.entry(row.table.as_str()).or_default().push(row);
        }
        Self { by_table }
    }

    /// The rows of the table labelled `table`, such as `C.8-50`, in the
    /// table's order, includes unexpanded.
    pub fn rows(&self, table: &str) -> Option<&[&'a ModuleAttribute]> {
        self.by_table.get(table).map(Vec::as_slice)
    }

    /// Every table label in the index.
    pub fn tables(&self) -> impl Iterator<Item = &'a str> + '_ {
        self.by_table.keys().copied()
    }

    /// Every attribute of the table labelled `table`, in the table's order,
    /// with each include replaced by the included table's attributes.
    ///
    /// An include of a table already being expanded on the way to it (the
    /// recursive Content Sequence of SR documents, for one) is left out, so
    /// a recursive structure is listed once. `None` if `table`, or a table it
    /// includes, is not in the index.
    pub fn expand(&self, table: &str) -> Option<Vec<Location<'a>>> {
        self.expand_within(table, None)
    }

    /// Like [`expand`](Self::expand), but only the attributes at depth less
    /// than `depth`, and a recursive include is followed again wherever it
    /// sits deeper than before, until that depth.
    pub fn expand_to_depth(&self, table: &str, depth: usize) -> Option<Vec<Location<'a>>> {
        self.expand_within(table, Some(depth))
    }

    fn expand_within(&self, table: &str, limit: Option<usize>) -> Option<Vec<Location<'a>>> {
        let (&table, _) = self.by_table.get_key_value(table)?;
        let mut out = Vec::new();
        let mut walk = Walk {
            index: self,
            limit,
            via: Vec::new(),
            chain: Vec::new(),
            out: &mut out,
        };
        walk.table(table, &[])?;
        Some(out)
    }
}

/// One expansion in progress.
struct Walk<'i, 'a> {
    index: &'i ModuleIndex<'a>,
    /// Attributes at this depth or deeper are left out.
    limit: Option<usize>,
    /// The included tables on the way to the table being walked.
    via: Vec<&'a str>,
    /// The tables being walked, each with the depth it was entered at.
    chain: Vec<(&'a str, usize)>,
    out: &'i mut Vec<Location<'a>>,
}

impl<'a> Walk<'_, 'a> {
    fn table(&mut self, table: &'a str, base: &[&'a str]) -> Option<()> {
        let rows = self.index.by_table.get(table)?;
        self.chain.push((table, base.len()));
        for &row in rows {
            let mut path = base.to_vec();
            path.extend(row.path.iter().map(String::as_str));
            if self.limit.is_some_and(|limit| path.len() >= limit) {
                continue;
            }
            match row.kind {
                ModuleRowKind::Attribute => self.out.push(Location {
                    path,
                    row,
                    via: self.via.clone(),
                }),
                ModuleRowKind::Include => {
                    let target = row.include.as_str();
                    let recursive = self.chain.iter().any(|&(entered, depth)| {
                        entered == target && (self.limit.is_none() || depth >= path.len())
                    });
                    if recursive {
                        continue;
                    }
                    self.via.push(target);
                    self.table(target, &path)?;
                    self.via.pop();
                }
            }
        }
        self.chain.pop();
        Some(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(table: &str, path: &[&str], tag: &str) -> ModuleAttribute {
        ModuleAttribute {
            kind: ModuleRowKind::Attribute,
            depth: path.len() as u32,
            path: path.iter().map(|t| t.to_string()).collect(),
            tag: tag.into(),
            name: "Name".into(),
            attribute_type: "1".into(),
            include: String::new(),
            cid: String::new(),
            occurrence: 1,
            edition: "2026c".into(),
            table: table.into(),
            xml_id: format!("x_{}", tag.trim_matches(['(', ')']).replace(',', "_")),
        }
    }

    fn include(table: &str, path: &[&str], target: &str) -> ModuleAttribute {
        ModuleAttribute {
            kind: ModuleRowKind::Include,
            tag: String::new(),
            attribute_type: String::new(),
            include: target.into(),
            ..row(table, path, "")
        }
    }

    /// A module with a sequence that includes a macro, which includes a
    /// second macro inside a sequence of its own, and a recursive macro.
    fn rows() -> Vec<ModuleAttribute> {
        vec![
            row("C.1-1", &[], "(0010,0010)"),
            row("C.1-1", &[], "(0008,1120)"),
            include("C.1-1", &["(0008,1120)"], "10-11"),
            row("C.1-1", &[], "(0010,0020)"),
            row("10-11", &[], "(0008,1150)"),
            row("10-11", &[], "(0008,1199)"),
            include("10-11", &["(0008,1199)"], "8.8-1"),
            row("8.8-1", &[], "(0008,0100)"),
            row("R-1", &[], "(0040,A730)"),
            include("R-1", &["(0040,A730)"], "R-1"),
            row("R-1", &[], "(0040,A010)"),
            include("R-1", &[], "R-1"),
            row("M-1", &[], "(0010,0010)"),
            include("M-1", &[], "X-9"),
        ]
    }

    fn full_paths(locations: &[Location]) -> Vec<String> {
        locations.iter().map(|l| l.full_path().join("/")).collect()
    }

    #[test]
    fn includes_are_expanded_under_their_sequence() {
        let rows = rows();
        let index = ModuleIndex::new(&rows);
        let expanded = index.expand("C.1-1").unwrap();
        assert_eq!(
            full_paths(&expanded),
            [
                "(0010,0010)",
                "(0008,1120)",
                "(0008,1120)/(0008,1150)",
                "(0008,1120)/(0008,1199)",
                "(0008,1120)/(0008,1199)/(0008,0100)",
                "(0010,0020)",
            ]
        );
        let code = &expanded[4];
        assert_eq!(code.depth(), 2);
        assert_eq!(code.row.table, "8.8-1");
        assert_eq!(code.via, ["10-11", "8.8-1"]);
        assert_eq!(expanded[0].via, Vec::<&str>::new());
    }

    #[test]
    fn the_rows_of_a_table_keep_their_includes() {
        let rows = rows();
        let index = ModuleIndex::new(&rows);
        assert_eq!(index.rows("C.1-1").unwrap().len(), 4);
        assert_eq!(index.rows("C.9-9"), None);
        assert_eq!(index.tables().count(), 5);
    }

    #[test]
    fn a_recursive_include_is_listed_once() {
        let rows = rows();
        let index = ModuleIndex::new(&rows);
        assert_eq!(
            full_paths(&index.expand("R-1").unwrap()),
            ["(0040,A730)", "(0040,A010)"]
        );
    }

    #[test]
    fn to_a_depth_a_recursive_include_is_followed_until_it() {
        let rows = rows();
        let index = ModuleIndex::new(&rows);
        assert_eq!(
            full_paths(&index.expand_to_depth("R-1", 3).unwrap()),
            [
                "(0040,A730)",
                "(0040,A730)/(0040,A730)",
                "(0040,A730)/(0040,A730)/(0040,A730)",
                "(0040,A730)/(0040,A730)/(0040,A010)",
                "(0040,A730)/(0040,A010)",
                "(0040,A010)",
            ]
        );
        assert_eq!(
            full_paths(&index.expand_to_depth("C.1-1", 1).unwrap()),
            ["(0010,0010)", "(0008,1120)", "(0010,0020)"]
        );
    }

    #[test]
    fn a_missing_table_does_not_expand() {
        let rows = rows();
        let index = ModuleIndex::new(&rows);
        assert_eq!(index.expand("C.9-9"), None);
        assert_eq!(index.expand("M-1"), None, "it includes a missing table");
    }
}
