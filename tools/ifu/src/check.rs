// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The IFU's drift checks, and `ifu update`, which writes the generated
//! parts. [`check`] fails, one message per problem, when:
//!
//! - a menu item or shortcut of the menu table is missing from the IFU;
//! - the IFU's version differs from the workspace's;
//! - a marker is unknown or malformed, a generated part is stale (it differs
//!   from what `ifu update` would write) or missing, or a stamped part is
//!   not empty;
//! - an image is linked but missing, or in `images/` but not linked, or is
//!   no PNG of [`crate::SHOT_SIZE`];
//! - a section's file is not in the order file, or the order file names a
//!   file that is not there.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use crate::generate::{self, Facts};
use crate::markers::{self, Marker};
use crate::{Docs, IMAGES_DIR, ORDER_FILE, SHOT_SIZE, image_links, is_own_image, png_size};

/// Every problem with the IFU in `dir`, against `facts`. Empty when the
/// IFU is current.
pub fn check(dir: &Path, facts: &Facts) -> Vec<String> {
    let docs = match Docs::load(dir) {
        Ok(docs) => docs,
        Err(error) => return vec![error],
    };
    let mut problems = Vec::new();
    problems.extend(order_problems(&docs));
    problems.extend(marker_problems(&docs, facts));
    problems.extend(menu_problems(&docs, facts));
    problems.extend(version_problems(&docs, facts));
    problems.extend(image_problems(&docs));
    problems
}

/// Every Markdown file in the folder is a section the order file lists.
fn order_problems(docs: &Docs) -> Vec<String> {
    let listed: BTreeSet<&str> = docs.sections.iter().map(|s| s.name.as_str()).collect();
    let mut problems = Vec::new();
    let Ok(entries) = std::fs::read_dir(&docs.dir) else {
        return vec![format!("{} cannot be read", docs.dir.display())];
    };
    let mut names: Vec<String> = entries
        .filter_map(Result::ok)
        .filter(|entry| entry.file_type().is_ok_and(|t| t.is_file()))
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .filter(|name| name.ends_with(".md"))
        .collect();
    names.sort();
    for name in names {
        if !listed.contains(name.as_str()) {
            problems.push(format!("{name} is not listed in {ORDER_FILE}"));
        }
    }
    problems
}

/// The markers: each known and well formed, each generated part current,
/// each stamped part empty, and every generated part there at least once.
fn marker_problems(docs: &Docs, facts: &Facts) -> Vec<String> {
    let mut problems = Vec::new();
    let mut seen = BTreeSet::new();
    for source in &docs.sections {
        let parts = match markers::parse(&source.text) {
            Ok(parts) => parts,
            Err(errors) => {
                problems.extend(errors.iter().map(|e| format!("{}: {e}", source.name)));
                continue;
            }
        };
        for part in parts {
            seen.insert(part.marker);
            let body = &source.text[part.body.clone()];
            match generate::body(part.marker, facts) {
                None if !body.is_empty() => problems.push(format!(
                    "{} line {}: ifu:{} is stamped when the IFU is built, so it must be empty",
                    source.name, part.line, part.marker
                )),
                Some(expected) if expected != body => problems.push(format!(
                    "{} line {}: ifu:{} is stale; run `cargo run -p ifu -- update`",
                    source.name, part.line, part.marker
                )),
                _ => {}
            }
        }
    }
    for marker in Marker::ALL {
        if !seen.contains(&marker) {
            problems.push(format!("no section has the ifu:{marker} part"));
        }
    }
    problems
}

/// The bodies of every `marker` part of `docs`.
fn bodies(docs: &Docs, marker: Marker) -> Vec<String> {
    docs.sections
        .iter()
        .filter_map(|source| {
            let parts = markers::parse(&source.text).ok()?;
            Some(
                parts
                    .into_iter()
                    .filter(|part| part.marker == marker)
                    .map(|part| source.text[part.body].to_owned())
                    .collect::<Vec<_>>(),
            )
        })
        .flatten()
        .collect()
}

/// Every item and shortcut of the menu table is in the IFU's menu list, on
/// its row, and every shortcut in its shortcut list.
fn menu_problems(docs: &Docs, facts: &Facts) -> Vec<String> {
    let menus = bodies(docs, Marker::Menus).join("\n");
    let shortcuts = bodies(docs, Marker::Shortcuts).join("\n");
    let mut problems = Vec::new();
    for menu in &facts.menus {
        for item in menu.items() {
            let row = menus
                .lines()
                .find(|line| line.starts_with(&format!("| {} |", item.title)));
            match row {
                None => problems.push(format!(
                    "the IFU's menu list has no {} › {}",
                    menu.title, item.title
                )),
                Some(row)
                    if !row.starts_with(&format!("| {} | {} |", item.title, item.shortcut)) =>
                {
                    problems.push(format!(
                        "the IFU's menu list does not give {} › {} the shortcut {:?}",
                        menu.title, item.title, item.shortcut
                    ))
                }
                Some(_) => {}
            }
            if !item.shortcut.is_empty() && !shortcuts.contains(&format!("| {} |", item.shortcut)) {
                problems.push(format!(
                    "the IFU's shortcut list has no {} ({} › {})",
                    item.shortcut, menu.title, item.title
                ));
            }
        }
    }
    problems
}

/// The IFU's version is the workspace's.
fn version_problems(docs: &Docs, facts: &Facts) -> Vec<String> {
    bodies(docs, Marker::Version)
        .into_iter()
        .filter(|version| version.trim() != facts.version)
        .map(|version| {
            format!(
                "the IFU says version {}, the workspace is {}",
                version.trim(),
                facts.version
            )
        })
        .collect()
}

/// Every image linked is there and is a screenshot of the right size, and
/// every file in the images folder is linked.
fn image_problems(docs: &Docs) -> Vec<String> {
    let mut problems = Vec::new();
    let mut linked = BTreeSet::new();
    for source in &docs.sections {
        for link in image_links(&source.text) {
            if !is_own_image(&link) {
                problems.push(format!(
                    "{}: the image {link} is not a PNG in {IMAGES_DIR}/ named in lower case",
                    source.name
                ));
                continue;
            }
            let name = link.trim_start_matches("images/").to_owned();
            let path = docs.dir.join(IMAGES_DIR).join(&name);
            match std::fs::read(&path) {
                Err(_) => problems.push(format!(
                    "{}: the image {link} is linked but missing",
                    source.name
                )),
                Ok(bytes) => match png_size(&bytes) {
                    None => problems.push(format!("{link} is not a PNG")),
                    Some(size) if size != SHOT_SIZE => problems.push(format!(
                        "{link} is {} × {}, not {} × {}",
                        size.0, size.1, SHOT_SIZE.0, SHOT_SIZE.1
                    )),
                    Some(_) => {}
                },
            }
            linked.insert(name);
        }
    }
    let images = docs.dir.join(IMAGES_DIR);
    if let Ok(entries) = std::fs::read_dir(&images) {
        let mut names: Vec<String> = entries
            .filter_map(Result::ok)
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        for name in names {
            if !linked.contains(&name) {
                problems.push(format!(
                    "{IMAGES_DIR}/{name} is committed but no section links it"
                ));
            }
        }
    }
    problems
}

/// Writes every generated part of the IFU in `dir` from `facts`, and every
/// stamped part empty. Returns the files it changed.
pub fn update(dir: &Path, facts: &Facts) -> Result<Vec<PathBuf>, String> {
    let docs = Docs::load(dir)?;
    let mut changed = Vec::new();
    for source in &docs.sections {
        let parts = markers::parse(&source.text).map_err(|errors| {
            let errors: Vec<String> = errors.iter().map(ToString::to_string).collect();
            format!("{}: {}", source.name, errors.join("; "))
        })?;
        let filled = markers::fill(&source.text, &parts, |marker| {
            Some(generate::body(marker, facts).unwrap_or_default())
        });
        if filled != source.text {
            let path = dir.join(&source.name);
            std::fs::write(&path, &filled).map_err(|e| format!("{}: {e}", path.display()))?;
            changed.push(path);
        }
    }
    Ok(changed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use sigiledit_facts::menus::{Item, Menu, OnWeb};

    /// The repository's root.
    fn root() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .ancestors()
            .nth(2)
            .expect("the repository root")
            .to_path_buf()
    }

    /// The facts of this checkout, with the workspace's own version.
    fn facts() -> Facts {
        let toml = std::fs::read_to_string(root().join("Cargo.toml")).unwrap();
        Facts::of_this_build(&generate::workspace_version(&toml).unwrap())
    }

    // Story 1052: the IFU in docs/ifu is current. This is the check that
    // fails the build on any drift: run `cargo run -p ifu -- update` for
    // the generated parts, and redraw or link the screenshots.
    #[test]
    fn the_repository_ifu_is_current() {
        let problems = check(&root().join(crate::DOCS_DIR), &facts());
        assert!(
            problems.is_empty(),
            "the IFU in docs/ifu has drifted:\n{}",
            problems.join("\n")
        );
    }

    /// A small IFU in a folder of its own, removed when dropped.
    struct Fixture(PathBuf);

    /// A 1440 × 900 PNG header, all the check reads.
    fn shot() -> Vec<u8> {
        let mut png = b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR".to_vec();
        png.extend_from_slice(&1440u32.to_be_bytes());
        png.extend_from_slice(&900u32.to_be_bytes());
        png
    }

    const TITLE: &str = "# Sigil Edit\n\nVersion <!-- ifu:version --><!-- /ifu:version -->, build <!-- ifu:build --><!-- /ifu:build -->, <!-- ifu:date --><!-- /ifu:date -->.\n";
    const BODY: &str = "# Using it\n\n![The window](images/window.png)\n\n<!-- ifu:statement -->\n<!-- /ifu:statement -->\n\n<!-- ifu:dicom-objects -->\n<!-- /ifu:dicom-objects -->\n\n<!-- ifu:limitations -->\n<!-- /ifu:limitations -->\n\n<!-- ifu:menus -->\n<!-- /ifu:menus -->\n\n<!-- ifu:shortcuts -->\n<!-- /ifu:shortcuts -->\n";

    impl Fixture {
        /// The fixture, its generated parts written from `facts`.
        fn new(test: &str, facts: &Facts) -> Self {
            let dir = std::env::temp_dir().join(format!("ifu-check-{test}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(dir.join(IMAGES_DIR)).unwrap();
            std::fs::write(dir.join(ORDER_FILE), "00-title.md\n01-body.md\n").unwrap();
            std::fs::write(dir.join("00-title.md"), TITLE).unwrap();
            std::fs::write(dir.join("01-body.md"), BODY).unwrap();
            std::fs::write(dir.join(IMAGES_DIR).join("window.png"), shot()).unwrap();
            let fixture = Fixture(dir);
            update(&fixture.0, facts).unwrap();
            fixture
        }

        fn edit(&self, file: &str, edit: impl FnOnce(String) -> String) {
            let path = self.0.join(file);
            let text = std::fs::read_to_string(&path).unwrap();
            std::fs::write(&path, edit(text)).unwrap();
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// A small menu table: one menu, one item.
    fn menus(title: &'static str, shortcut: &'static str) -> Vec<Menu> {
        let item: &'static [Item] = Box::leak(Box::new([Item {
            title,
            shortcut,
            enabled: true,
            stateful: false,
            submenu: false,
            submenu_items: &[],
            on_web: OnWeb::Shown,
        }]));
        let groups: &'static [&'static [Item]] = Box::leak(Box::new([item]));
        vec![Menu {
            title: "File",
            groups,
        }]
    }

    fn small_facts() -> Facts {
        Facts {
            menus: menus("Open File…", "Ctrl+O"),
            ..facts()
        }
    }

    #[test]
    fn a_fixture_written_by_update_passes() {
        let facts = small_facts();
        let fixture = Fixture::new("current", &facts);
        assert_eq!(check(&fixture.0, &facts), Vec::<String>::new());
        // A second update changes nothing.
        assert_eq!(update(&fixture.0, &facts).unwrap(), Vec::<PathBuf>::new());
    }

    // Story 1052's acceptance: a menu item changes, and the check fails
    // until the IFU is regenerated. The menu table is a copy passed to the
    // check, so the app's own table is never edited.
    #[test]
    fn a_changed_menu_item_fails_until_the_ifu_is_regenerated() {
        let facts = small_facts();
        let fixture = Fixture::new("menu", &facts);
        let renamed = Facts {
            menus: menus("Open Files…", "Ctrl+O"),
            ..facts.clone()
        };
        let problems = check(&fixture.0, &renamed);
        assert!(
            problems.contains(&"the IFU's menu list has no File › Open Files…".to_owned()),
            "{problems:#?}"
        );
        assert!(problems.iter().any(|p| p.contains("ifu:menus is stale")));
        update(&fixture.0, &renamed).unwrap();
        assert_eq!(check(&fixture.0, &renamed), Vec::<String>::new());

        // A shortcut changes: the same.
        let rebound = Facts {
            menus: menus("Open Files…", "Ctrl+Shift+P"),
            ..facts
        };
        let problems = check(&fixture.0, &rebound);
        assert!(
            problems.contains(&"the IFU's menu list does not give File › Open Files… the shortcut \"Ctrl+Shift+P\"".to_owned()),
            "{problems:#?}"
        );
        assert!(
            problems
                .iter()
                .any(|p| p.contains("shortcut list has no Ctrl+Shift+P"))
        );
        update(&fixture.0, &rebound).unwrap();
        assert_eq!(check(&fixture.0, &rebound), Vec::<String>::new());
    }

    #[test]
    fn a_version_other_than_the_workspaces_fails() {
        let facts = small_facts();
        let fixture = Fixture::new("version", &facts);
        let bumped = Facts {
            version: "9.9.9".into(),
            ..facts
        };
        let problems = check(&fixture.0, &bumped);
        assert!(
            problems
                .iter()
                .any(|p| p.starts_with("the IFU says version ")
                    && p.ends_with(", the workspace is 9.9.9")),
            "{problems:#?}"
        );
        update(&fixture.0, &bumped).unwrap();
        assert_eq!(check(&fixture.0, &bumped), Vec::<String>::new());
    }

    #[test]
    fn an_unknown_marker_fails() {
        let facts = small_facts();
        let fixture = Fixture::new("unknown", &facts);
        fixture.edit("01-body.md", |text| {
            text + "\n<!-- ifu:menu-list --><!-- /ifu:menu-list -->\n"
        });
        let problems = check(&fixture.0, &facts);
        assert!(
            problems
                .iter()
                .any(|p| p.contains("unknown marker ifu:menu-list")),
            "{problems:#?}"
        );
    }

    #[test]
    fn a_stale_or_missing_generated_part_fails() {
        let facts = small_facts();
        let fixture = Fixture::new("stale", &facts);
        // Hand-edited limitations: stale.
        fixture.edit("01-body.md", |text| {
            text.replacen(
                "<!-- ifu:limitations -->\n",
                "<!-- ifu:limitations -->\n- Edited by hand.\n",
                1,
            )
        });
        let problems = check(&fixture.0, &facts);
        assert!(
            problems
                .iter()
                .any(|p| p.contains("ifu:limitations is stale")),
            "{problems:#?}"
        );
        // A build written into the sources: refused, as it is stamped.
        fixture.edit("00-title.md", |text| {
            text.replace(
                "<!-- ifu:build --><!-- /ifu:build -->",
                "<!-- ifu:build -->abc<!-- /ifu:build -->",
            )
        });
        let problems = check(&fixture.0, &facts);
        assert!(
            problems.iter().any(|p| p.contains("ifu:build is stamped")),
            "{problems:#?}"
        );
        update(&fixture.0, &facts).unwrap();
        assert_eq!(check(&fixture.0, &facts), Vec::<String>::new());
        // A part removed: missing.
        fixture.edit("01-body.md", |text| {
            text.replace("<!-- ifu:statement -->", "")
                .replace("<!-- /ifu:statement -->", "")
        });
        let problems = check(&fixture.0, &facts);
        assert!(
            problems.contains(&"no section has the ifu:statement part".to_owned()),
            "{problems:#?}"
        );
    }

    #[test]
    fn an_image_linked_but_missing_or_committed_but_not_linked_fails() {
        let facts = small_facts();
        let fixture = Fixture::new("images", &facts);
        let images = fixture.0.join(IMAGES_DIR);
        std::fs::remove_file(images.join("window.png")).unwrap();
        std::fs::write(images.join("other.png"), shot()).unwrap();
        let problems = check(&fixture.0, &facts);
        assert!(
            problems.contains(
                &"01-body.md: the image images/window.png is linked but missing".to_owned()
            ),
            "{problems:#?}"
        );
        assert!(
            problems.contains(&"images/other.png is committed but no section links it".to_owned()),
            "{problems:#?}"
        );
        // The wrong size fails too.
        std::fs::remove_file(images.join("other.png")).unwrap();
        let mut small = b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR".to_vec();
        small.extend_from_slice(&800u32.to_be_bytes());
        small.extend_from_slice(&600u32.to_be_bytes());
        std::fs::write(images.join("window.png"), small).unwrap();
        assert_eq!(
            check(&fixture.0, &facts),
            ["images/window.png is 800 × 600, not 1440 × 900"]
        );
    }

    #[test]
    fn a_section_left_out_of_the_order_fails() {
        let facts = small_facts();
        let fixture = Fixture::new("order", &facts);
        std::fs::write(fixture.0.join("02-extra.md"), "# Extra\n").unwrap();
        assert_eq!(
            check(&fixture.0, &facts),
            ["02-extra.md is not listed in order.txt"]
        );
    }

    // The IFU's statement is the one Help shows, word for word.
    #[test]
    fn the_ifu_holds_the_statement_help_shows() {
        let docs = Docs::load(&root().join(crate::DOCS_DIR)).unwrap();
        let body = bodies(&docs, Marker::Statement).join("");
        let paragraphs: Vec<&str> = body
            .lines()
            .filter_map(|line| line.strip_prefix("> "))
            .skip(1)
            .collect();
        assert_eq!(
            paragraphs.join("\n\n"),
            sigiledit_facts::statement::STATEMENT_TEXT
        );
    }

    // The title page names the product's maker and Sigil Factory, as Help ›
    // About SigilEdit does.
    #[test]
    fn the_title_page_says_built_by_sigil_factory() {
        let docs = Docs::load(&root().join(crate::DOCS_DIR)).unwrap();
        let title = &docs.sections[0].text;
        assert!(title.contains(sigiledit_facts::BUILT_BY), "{title}");
        assert!(title.contains(sigiledit_facts::FACTORY_URL), "{title}");
    }
}
