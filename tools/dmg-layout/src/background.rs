// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The window's background picture, rendered from its one source,
//! `assets/dmg/background.svg`, at 1× and 2×.
//!
//! The words are SVG text, drawn with the font the app ships, IBM Plex Sans
//! SemiBold, which is loaded from its file into a font database of its
//! own: no system font is loaded, so the picture is the same wherever it is
//! built. resvg leaves out text it has no font for without an error, so
//! rendering fails here unless the font names its family and every text
//! element was laid out.

use std::sync::Arc;

use resvg::tiny_skia::{Pixmap, Transform};
use resvg::usvg::{Group, Node, Options, Tree, fontdb};

/// The family the background's words are set in.
pub const FONT_FAMILY: &str = "IBM Plex Sans";

/// A font database holding only the font in `font`, the bytes of a font
/// file, which must name [`FONT_FAMILY`].
pub fn font_database(font: Vec<u8>) -> Result<fontdb::Database, String> {
    let mut db = fontdb::Database::new();
    db.load_font_data(font);
    let has_family = db
        .faces()
        .any(|face| face.families.iter().any(|(name, _)| name == FONT_FAMILY));
    if has_family {
        Ok(db)
    } else {
        Err(format!("the font is not {FONT_FAMILY}"))
    }
}

/// Parses the background's SVG, `svg`, setting its words in the fonts of
/// `db`. Fails when a text element could not be laid out.
pub fn load(svg: &[u8], db: fontdb::Database) -> Result<Tree, String> {
    let options = Options {
        font_family: FONT_FAMILY.to_string(),
        fontdb: Arc::new(db),
        ..Options::default()
    };
    let tree = Tree::from_data(svg, &options).map_err(|e| format!("not a valid SVG: {e}"))?;
    // usvg drops a text element it has no font for, so no text at all is
    // also words that could not be set.
    let (texts, drawn) = count_text(tree.root());
    if texts == 0 || drawn != texts {
        return Err(format!(
            "its words could not be set in {FONT_FAMILY} ({drawn} of {texts} text elements were)"
        ));
    }
    Ok(tree)
}

/// The number of text elements in `group`, and how many of them were laid
/// out into glyph outlines.
fn count_text(group: &Group) -> (usize, usize) {
    group
        .children()
        .iter()
        .fold((0, 0), |(texts, drawn), node| match node {
            Node::Text(text) => (
                texts + 1,
                drawn + usize::from(text.flattened().has_children()),
            ),
            Node::Group(group) => {
                let (t, d) = count_text(group);
                (texts + t, drawn + d)
            }
            _ => (texts, drawn),
        })
}

/// `tree` rendered at `scale` times its size.
pub fn render(tree: &Tree, scale: u32) -> Result<Pixmap, String> {
    let size = tree.size().to_int_size();
    let (width, height) = (size.width() * scale, size.height() * scale);
    let mut pixmap =
        Pixmap::new(width, height).ok_or_else(|| format!("could not render at {scale}×"))?;
    let s = scale as f32;
    resvg::render(tree, Transform::from_scale(s, s), &mut pixmap.as_mut());
    Ok(pixmap)
}

/// `tree` rendered at `scale` times its size, as a PNG.
pub fn render_png(tree: &Tree, scale: u32) -> Result<Vec<u8>, String> {
    render(tree, scale)?
        .encode_png()
        .map_err(|e| format!("could not encode the background: {e}"))
}
