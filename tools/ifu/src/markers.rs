// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The markers that say where generated text goes in the Markdown sources:
//! `<!-- ifu:NAME -->` opens a part and `<!-- /ifu:NAME -->` closes it, and
//! what lies between is generated. Parts are never nested.

use std::fmt;

/// The opening of a marker's tag, before its name.
const OPEN: &str = "<!-- ifu:";
/// The opening of a closing tag, before its name.
const CLOSE: &str = "<!-- /ifu:";
/// The end of either tag.
const TAG_END: &str = " -->";

/// Every marker there is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Marker {
    /// The workspace's version, from `Cargo.toml`. Inline.
    Version,
    /// The build: the commit the IFU was built from. Stamped when the IFU
    /// is rendered, so its body is empty in the sources. Inline.
    Build,
    /// The date of that commit. Stamped as [`Marker::Build`] is. Inline.
    Date,
    /// Every menu with its items and shortcuts, from the menu table.
    Menus,
    /// Every keyboard shortcut, from the menu table.
    Shortcuts,
    /// The "Not for clinical use" statement, from the string Help shows.
    Statement,
    /// The DICOM objects, from the bundled Standard.
    DicomObjects,
    /// The known limitations, from `sigiledit-facts`.
    Limitations,
}

impl Marker {
    /// Every marker, in the order the IFU first uses them.
    pub const ALL: [Marker; 8] = [
        Marker::Version,
        Marker::Build,
        Marker::Date,
        Marker::Statement,
        Marker::DicomObjects,
        Marker::Limitations,
        Marker::Menus,
        Marker::Shortcuts,
    ];

    /// The marker's name, as the tags write it.
    pub fn name(self) -> &'static str {
        match self {
            Marker::Version => "version",
            Marker::Build => "build",
            Marker::Date => "date",
            Marker::Menus => "menus",
            Marker::Shortcuts => "shortcuts",
            Marker::Statement => "statement",
            Marker::DicomObjects => "dicom-objects",
            Marker::Limitations => "limitations",
        }
    }

    /// The marker named `name`, if there is one.
    pub fn from_name(name: &str) -> Option<Marker> {
        Marker::ALL.into_iter().find(|marker| marker.name() == name)
    }

    /// Whether the part is filled in only when the IFU is rendered, and so
    /// is left empty in the committed sources.
    pub fn is_stamped(self) -> bool {
        matches!(self, Marker::Build | Marker::Date)
    }

    /// Whether the part is a few words in a line, rather than blocks of
    /// its own.
    pub fn is_inline(self) -> bool {
        matches!(self, Marker::Version | Marker::Build | Marker::Date)
    }
}

impl fmt::Display for Marker {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

/// One generated part of a source: its marker and where its body lies.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Part {
    /// The part's marker.
    pub marker: Marker,
    /// The byte range of the body, between the two tags.
    pub body: std::ops::Range<usize>,
    /// The byte range of the whole part, both tags included.
    pub whole: std::ops::Range<usize>,
    /// The line the opening tag is on, from 1.
    pub line: usize,
}

/// What is wrong with a source's markers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MarkerError {
    /// A tag names no marker there is.
    Unknown {
        /// The name the tag gives.
        name: String,
        /// Its line, from 1.
        line: usize,
    },
    /// A tag is not closed with ` -->`.
    Malformed {
        /// Its line, from 1.
        line: usize,
    },
    /// A part is opened and not closed before the next tag or the end.
    Unclosed {
        /// The part's marker.
        marker: Marker,
        /// Its line, from 1.
        line: usize,
    },
    /// A closing tag closes no open part, or another part than the one
    /// open.
    Stray {
        /// The marker the tag closes.
        marker: Marker,
        /// Its line, from 1.
        line: usize,
    },
}

impl fmt::Display for MarkerError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            MarkerError::Unknown { name, line } => {
                write!(f, "line {line}: unknown marker ifu:{name}")
            }
            MarkerError::Malformed { line } => {
                write!(f, "line {line}: a marker tag not closed with \" -->\"")
            }
            MarkerError::Unclosed { marker, line } => {
                write!(f, "line {line}: ifu:{marker} is not closed")
            }
            MarkerError::Stray { marker, line } => {
                write!(f, "line {line}: /ifu:{marker} closes no open ifu:{marker}")
            }
        }
    }
}

/// The line of byte `at` in `text`, from 1.
fn line_of(text: &str, at: usize) -> usize {
    text[..at].matches('\n').count() + 1
}

/// Every generated part of `text`, in order, or every error in its
/// markers.
pub fn parse(text: &str) -> Result<Vec<Part>, Vec<MarkerError>> {
    let mut parts = Vec::new();
    let mut errors = Vec::new();
    let mut open: Option<(Marker, usize, usize)> = None;
    let mut at = 0;
    while let Some(found) = text[at..].find("<!-- ") {
        let start = at + found;
        let (closing, name_start) = if text[start..].starts_with(CLOSE) {
            (true, start + CLOSE.len())
        } else if text[start..].starts_with(OPEN) {
            (false, start + OPEN.len())
        } else {
            at = start + 1;
            continue;
        };
        let line = line_of(text, start);
        let Some(name_len) = text[name_start..].find(TAG_END) else {
            errors.push(MarkerError::Malformed { line });
            break;
        };
        let name = &text[name_start..name_start + name_len];
        if name.contains(char::is_whitespace) || name.contains("-->") {
            errors.push(MarkerError::Malformed { line });
            at = name_start;
            continue;
        }
        let end = name_start + name_len + TAG_END.len();
        at = end;
        let Some(marker) = Marker::from_name(name) else {
            errors.push(MarkerError::Unknown {
                name: name.to_owned(),
                line,
            });
            continue;
        };
        match (closing, open.take()) {
            (false, None) => open = Some((marker, start, end)),
            (false, Some((was, _, _))) => {
                errors.push(MarkerError::Unclosed {
                    marker: was,
                    line: line_of(text, start),
                });
                open = Some((marker, start, end));
            }
            (true, Some((was, open_start, body_start))) if was == marker => parts.push(Part {
                marker,
                body: body_start..start,
                whole: open_start..end,
                line: line_of(text, open_start),
            }),
            (true, other) => {
                errors.push(MarkerError::Stray { marker, line });
                open = other;
            }
        }
    }
    if let Some((marker, start, _)) = open {
        errors.push(MarkerError::Unclosed {
            marker,
            line: line_of(text, start),
        });
    }
    if errors.is_empty() {
        Ok(parts)
    } else {
        Err(errors)
    }
}

/// `text` with the body of each part replaced by what `body` gives for its
/// marker, the tags kept; a part for which it gives `None` is left as it
/// is.
pub fn fill(text: &str, parts: &[Part], mut body: impl FnMut(Marker) -> Option<String>) -> String {
    let mut out = String::with_capacity(text.len());
    let mut at = 0;
    for part in parts {
        out.push_str(&text[at..part.body.start]);
        match body(part.marker) {
            Some(new) => out.push_str(&new),
            None => out.push_str(&text[part.body.clone()]),
        }
        at = part.body.end;
    }
    out.push_str(&text[at..]);
    out
}

/// `text` with every part replaced by its body as `body` gives it (or as
/// it stands, for `None`), the tags dropped: the Markdown a reader sees.
pub fn strip(text: &str, parts: &[Part], mut body: impl FnMut(Marker) -> Option<String>) -> String {
    let mut out = String::with_capacity(text.len());
    let mut at = 0;
    for part in parts {
        out.push_str(&text[at..part.whole.start]);
        match body(part.marker) {
            Some(new) => out.push_str(&new),
            None => out.push_str(&text[part.body.clone()]),
        }
        at = part.whole.end;
    }
    out.push_str(&text[at..]);
    out
}

/// The body a block part holds for the generated Markdown `markdown`: on
/// lines of its own between the tags.
pub fn block_body(markdown: &str) -> String {
    format!("\n{}\n", markdown.trim_end())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_marker_is_named_once() {
        for marker in Marker::ALL {
            assert_eq!(Marker::from_name(marker.name()), Some(marker));
        }
        assert_eq!(Marker::from_name("versions"), None);
    }

    #[test]
    fn parts_are_found_with_their_bodies() {
        let text = "Version <!-- ifu:version -->0.4.0<!-- /ifu:version -->.\n\n<!-- ifu:menus -->\nM\n<!-- /ifu:menus -->\n";
        let parts = parse(text).unwrap();
        assert_eq!(parts.len(), 2);
        assert_eq!(parts[0].marker, Marker::Version);
        assert_eq!(&text[parts[0].body.clone()], "0.4.0");
        assert_eq!(parts[1].marker, Marker::Menus);
        assert_eq!(&text[parts[1].body.clone()], "\nM\n");
        assert_eq!(parts[1].line, 3);
    }

    #[test]
    fn other_comments_are_not_markers() {
        assert_eq!(parse("<!-- a note -->\ntext <!-- x -->").unwrap(), []);
    }

    // Story 1052: an unknown marker fails the check.
    #[test]
    fn an_unknown_marker_is_an_error() {
        let errors = parse("a\n<!-- ifu:menu -->x<!-- /ifu:menu -->").unwrap_err();
        assert_eq!(
            errors[0],
            MarkerError::Unknown {
                name: "menu".into(),
                line: 2
            }
        );
        assert_eq!(errors[0].to_string(), "line 2: unknown marker ifu:menu");
    }

    #[test]
    fn an_unclosed_or_stray_marker_is_an_error() {
        assert_eq!(
            parse("<!-- ifu:menus -->x").unwrap_err(),
            [MarkerError::Unclosed {
                marker: Marker::Menus,
                line: 1
            }]
        );
        assert_eq!(
            parse("x<!-- /ifu:menus -->").unwrap_err(),
            [MarkerError::Stray {
                marker: Marker::Menus,
                line: 1
            }]
        );
        assert_eq!(
            parse("<!-- ifu:menus -->x<!-- /ifu:shortcuts -->").unwrap_err()[0],
            MarkerError::Stray {
                marker: Marker::Shortcuts,
                line: 1
            }
        );
        assert!(matches!(
            parse("<!-- ifu:menus").unwrap_err()[0],
            MarkerError::Malformed { line: 1 }
        ));
    }

    #[test]
    fn fill_replaces_bodies_and_strip_drops_tags() {
        let text = "v<!-- ifu:version -->old<!-- /ifu:version -->, b<!-- ifu:build --><!-- /ifu:build -->.";
        let parts = parse(text).unwrap();
        let filled = fill(text, &parts, |m| {
            (m == Marker::Version).then(|| "0.4.0".to_owned())
        });
        assert_eq!(
            filled,
            "v<!-- ifu:version -->0.4.0<!-- /ifu:version -->, b<!-- ifu:build --><!-- /ifu:build -->."
        );
        let parts = parse(&filled).unwrap();
        let stripped = strip(&filled, &parts, |m| {
            (m == Marker::Build).then(|| "abc123".to_owned())
        });
        assert_eq!(stripped, "v0.4.0, babc123.");
    }

    #[test]
    fn a_block_body_is_on_lines_of_its_own() {
        assert_eq!(block_body("| a |\n\n"), "\n| a |\n");
    }
}
