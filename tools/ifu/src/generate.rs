// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The parts of the IFU generated from the code: what each [`Marker`] holds,
//! from [`Facts`].

use std::fmt::Write as _;

use sigiledit_facts::menus::{Item, Menu, OnWeb, ViewTab};

use crate::markers::{self, Marker};

/// What the generated parts are made from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Facts {
    /// The workspace's version, from its `Cargo.toml`.
    pub version: String,
    /// The menu bar's table.
    pub menus: Vec<Menu>,
    /// The view tabs, in the tab row's order, with their shortcuts.
    pub view_tabs: Vec<ViewTab>,
    /// The "Not for clinical use" statement's heading.
    pub statement_heading: String,
    /// The statement, its paragraphs separated by blank lines.
    pub statement: String,
    /// The known limitations, one each.
    pub limitations: Vec<String>,
    /// The DICOM objects.
    pub dicom: DicomObjects,
}

/// The DICOM objects the IFU lists, from the bundled DICOM Standard.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DicomObjects {
    /// The Standard's edition, such as `2026c`.
    pub edition: String,
    /// How many Storage SOP Classes the edition has.
    pub storage_classes: usize,
    /// The objects SigilEdit checks further, one row each.
    pub checked: Vec<CheckedObject>,
}

/// One object SigilEdit checks further than any DICOM file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckedObject {
    /// The IOD's name, such as `RT Plan`.
    pub name: String,
    /// Its Storage SOP Classes' names.
    pub sop_classes: Vec<String>,
    /// Whether its Type 1C and 2C conditions are checked.
    pub conditions: bool,
    /// Whether its references to other objects are followed.
    pub references: bool,
    /// Whether its coded values are checked against their context groups.
    pub coded_values: bool,
}

impl DicomObjects {
    /// The objects of the DICOM Standard SigilEdit bundles.
    pub fn bundled() -> DicomObjects {
        use sigiledit_standard::schema::{CONDITION_IODS, REFERENCE_IODS, RT_IODS};
        let mut names: Vec<&str> = Vec::new();
        for name in CONDITION_IODS.iter().chain(&REFERENCE_IODS).chain(&RT_IODS) {
            if !names.contains(name) {
                names.push(name);
            }
        }
        let checked = names
            .into_iter()
            .map(|name| {
                let mut tables: Vec<&str> = sigiledit_standard::iods()
                    .iter()
                    .filter(|row| row.iod_name == name)
                    .map(|row| row.iod.as_str())
                    .collect();
                tables.dedup();
                let sop_classes = sigiledit_standard::sop_classes()
                    .iter()
                    .filter(|class| tables.contains(&class.iod.as_str()))
                    .map(|class| class.name.clone())
                    .collect();
                CheckedObject {
                    name: name.to_owned(),
                    sop_classes,
                    conditions: CONDITION_IODS.contains(&name),
                    references: REFERENCE_IODS.contains(&name),
                    coded_values: RT_IODS.contains(&name),
                }
            })
            .collect();
        DicomObjects {
            edition: sigiledit_standard::EDITION.to_owned(),
            storage_classes: sigiledit_standard::sop_classes().len(),
            checked,
        }
    }
}

impl Facts {
    /// The facts of this checkout, with the workspace's `version`.
    pub fn of_this_build(version: &str) -> Facts {
        Facts {
            version: version.to_owned(),
            menus: sigiledit_facts::menus::MENU_BAR.to_vec(),
            view_tabs: sigiledit_facts::menus::VIEW_TABS.to_vec(),
            statement_heading: sigiledit_facts::statement::HEADING.to_owned(),
            statement: sigiledit_facts::statement::STATEMENT_TEXT.to_owned(),
            limitations: sigiledit_facts::known_limitations(),
            dicom: DicomObjects::bundled(),
        }
    }
}

/// The version a workspace `Cargo.toml` gives in `[workspace.package]`.
pub fn workspace_version(cargo_toml: &str) -> Option<String> {
    let mut in_package = false;
    for line in cargo_toml.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            in_package = line == "[workspace.package]";
            continue;
        }
        if in_package {
            let Some(rest) = line.strip_prefix("version") else {
                continue;
            };
            let value = rest.trim_start().strip_prefix('=')?.trim();
            return Some(value.trim_matches('"').to_owned());
        }
    }
    None
}

/// A shortcut as the design writes it, such as `Ctrl+Shift+O`, as macOS
/// shows it: Cmd for Ctrl and Option for Alt, as Slint maps them.
pub fn mac_shortcut(shortcut: &str) -> String {
    let (modifiers, key) = match shortcut.strip_suffix("++") {
        Some(modifiers) => (modifiers, "+"),
        None => shortcut.rsplit_once('+').unwrap_or(("", shortcut)),
    };
    let mut parts: Vec<&str> = modifiers
        .split('+')
        .filter(|part| !part.is_empty())
        .map(|modifier| match modifier {
            "Ctrl" => "Cmd",
            "Alt" => "Option",
            other => other,
        })
        .collect();
    parts.push(key);
    parts.join("+")
}

/// A table cell's text, with `|` escaped.
fn cell(text: &str) -> String {
    text.replace('|', "\\|")
}

/// What the menu list says of `item` beyond its shortcut.
fn notes(item: &Item) -> String {
    let mut notes = Vec::new();
    if !item.enabled && !item.stateful {
        notes.push("Not yet available".to_owned());
    }
    if item.submenu && !item.submenu_items.is_empty() {
        let titles: Vec<&str> = item.submenu_items.iter().map(|sub| sub.title).collect();
        notes.push(format!("Submenu: {}", titles.join(", ")));
    }
    match item.on_web {
        OnWeb::Shown => {}
        OnWeb::Disabled => notes.push("Disabled in the web build".to_owned()),
        OnWeb::Absent => notes.push("Not in the web build".to_owned()),
    }
    notes.join(". ")
}

/// The menus, each as a table of its items with their shortcuts.
fn menus(facts: &Facts) -> String {
    let mut out = String::new();
    for menu in &facts.menus {
        let _ = write!(
            out,
            "**{}**\n\n| Item | Shortcut | On macOS | Notes |\n| --- | --- | --- | --- |\n",
            menu.title
        );
        for item in menu.items() {
            let (windows, mac) = if item.shortcut.is_empty() {
                (String::new(), String::new())
            } else {
                (item.shortcut.to_owned(), mac_shortcut(item.shortcut))
            };
            let _ = writeln!(
                out,
                "| {} | {} | {} | {} |",
                cell(item.title),
                cell(&windows),
                cell(&mac),
                cell(&notes(item))
            );
        }
        out.push('\n');
    }
    out
}

/// Every shortcut, in the menus' order, with the item it chooses.
fn shortcuts(facts: &Facts) -> String {
    let mut out = String::from("| Shortcut | On macOS | Does |\n| --- | --- | --- |\n");
    for menu in &facts.menus {
        for item in menu.items().filter(|item| !item.shortcut.is_empty()) {
            let later = if !item.enabled && !item.stateful {
                " (not yet available)"
            } else {
                ""
            };
            let _ = writeln!(
                out,
                "| {} | {} | {} › {}{later} |",
                cell(item.shortcut),
                cell(&mac_shortcut(item.shortcut)),
                menu.title,
                cell(item.title)
            );
        }
    }
    if !facts.view_tabs.is_empty() {
        let tabs: Vec<String> = facts
            .view_tabs
            .iter()
            .map(|tab| format!("{} {}", tab.shortcut, tab.menu_title))
            .collect();
        let (first, last) = (
            &facts.view_tabs[0],
            &facts.view_tabs[facts.view_tabs.len() - 1],
        );
        let _ = write!(
            out,
            "\nThe view tabs are always there, in this order, and none can be closed, so their \
             shortcuts never change: {}. On macOS they are {} to {}.\n",
            tabs.join(", "),
            mac_shortcut(first.shortcut),
            mac_shortcut(last.shortcut)
        );
    }
    out
}

/// The statement, as a quotation of its heading and paragraphs.
fn statement(facts: &Facts) -> String {
    let mut out = format!("> **{}**\n", facts.statement_heading);
    for paragraph in facts.statement.split("\n\n") {
        let _ = write!(out, ">\n> {paragraph}\n");
    }
    out
}

/// The DICOM objects: what every file gets, then a table of the objects
/// checked further.
fn dicom_objects(facts: &Facts) -> String {
    let dicom = &facts.dicom;
    let mark = |on: bool| if on { "Yes" } else { "" };
    let mut out = format!(
        "SigilEdit carries the DICOM Standard, edition {}. It opens and edits the tags of any \
         DICOM file, names each of the Standard's {} Storage SOP Classes, and checks every \
         value against its VR and VM. These objects are checked further:\n\n\
         | Object | Storage SOP Classes | Conditions (Type 1C, 2C) | References | Coded values |\n\
         | --- | --- | --- | --- | --- |\n",
        dicom.edition, dicom.storage_classes
    );
    for object in &dicom.checked {
        let _ = writeln!(
            out,
            "| {} | {} | {} | {} | {} |",
            cell(&object.name),
            cell(&object.sop_classes.join(", ")),
            mark(object.conditions),
            mark(object.references),
            mark(object.coded_values)
        );
    }
    out
}

/// The known limitations, a bullet each.
fn limitations(facts: &Facts) -> String {
    facts
        .limitations
        .iter()
        .map(|item| format!("- {item}\n"))
        .collect()
}

/// The body the part of `marker` holds, from `facts`: what lies between
/// its tags. `None` for a stamped part, which is empty in the sources.
pub fn body(marker: Marker, facts: &Facts) -> Option<String> {
    let markdown = match marker {
        Marker::Version => return Some(facts.version.clone()),
        Marker::Build | Marker::Date => return None,
        Marker::Menus => menus(facts),
        Marker::Shortcuts => shortcuts(facts),
        Marker::Statement => statement(facts),
        Marker::DicomObjects => dicom_objects(facts),
        Marker::Limitations => limitations(facts),
    };
    Some(markers::block_body(&markdown))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_workspace_version_is_read() {
        let toml = "[workspace]\nmembers = []\n\n[workspace.package]\nversion = \"0.4.0\"\nedition = \"2024\"\n";
        assert_eq!(workspace_version(toml).as_deref(), Some("0.4.0"));
        assert_eq!(workspace_version("[package]\nversion = \"1\"\n"), None);
    }

    #[test]
    fn mac_shortcuts_use_cmd_and_option() {
        assert_eq!(mac_shortcut("Ctrl+Shift+O"), "Cmd+Shift+O");
        assert_eq!(mac_shortcut("Alt+Up"), "Option+Up");
        assert_eq!(mac_shortcut("F7"), "F7");
        assert_eq!(mac_shortcut("Ctrl++"), "Cmd++");
        assert_eq!(mac_shortcut("Ctrl+,"), "Cmd+,");
    }

    #[test]
    fn every_menu_item_and_shortcut_is_listed() {
        let facts = Facts::of_this_build("0.4.0");
        let menus = body(Marker::Menus, &facts).unwrap();
        for menu in &facts.menus {
            assert!(menus.contains(&format!("**{}**", menu.title)));
            for item in menu.items() {
                assert!(
                    menus.contains(&format!("| {} | {} |", item.title, item.shortcut)),
                    "{}",
                    item.title
                );
            }
        }
        assert!(menus.contains("| Exit | Alt+F4 | Option+F4 | Not in the web build |"));
        assert!(menus.contains("| Open Recent |  |  | Not yet available |"));
        assert!(menus.contains("Submenu: BRTO-II, MMRO-III, TPPC"));
        let shortcuts = body(Marker::Shortcuts, &facts).unwrap();
        assert!(shortcuts.contains("| Ctrl+S | Cmd+S | File › Save |"));
        assert!(shortcuts.contains(
            "always there, in this order, and none can be closed, so their shortcuts never \
             change: Ctrl+1 Tag Tree, Ctrl+2 Graphics, Ctrl+3 Beam's-Eye View, Ctrl+4 \
             Compliance, Ctrl+5 Reference Graph. On macOS they are Cmd+1 to Cmd+5."
        ));
        assert!(shortcuts.contains("| Ctrl+5 | Cmd+5 | View › Reference Graph |"));
        assert!(!shortcuts.contains("While the Reference Graph's tab is open"));
    }

    #[test]
    fn the_statement_is_quoted_whole() {
        let facts = Facts::of_this_build("0.4.0");
        let quoted = body(Marker::Statement, &facts).unwrap();
        let unquoted: Vec<&str> = quoted
            .lines()
            .filter_map(|line| line.strip_prefix("> "))
            .skip(1)
            .collect();
        assert_eq!(
            unquoted.join("\n\n"),
            sigiledit_facts::statement::STATEMENT_TEXT
        );
    }

    #[test]
    fn the_dicom_objects_come_from_the_bundled_standard() {
        let dicom = DicomObjects::bundled();
        assert_eq!(dicom.edition, sigiledit_standard::EDITION);
        assert!(dicom.storage_classes > 100);
        let plan = dicom.checked.iter().find(|o| o.name == "RT Plan").unwrap();
        assert_eq!(plan.sop_classes, ["RT Plan Storage"]);
        assert!(plan.conditions && plan.references && plan.coded_values);
        let ct = dicom.checked.iter().find(|o| o.name == "CT Image").unwrap();
        assert!(ct.sop_classes.contains(&"CT Image Storage".to_owned()));
        assert!(
            dicom.checked.iter().all(|o| !o.sop_classes.is_empty()),
            "{:?}",
            dicom.checked
        );
    }

    #[test]
    fn stamped_parts_have_no_body() {
        let facts = Facts::of_this_build("0.4.0");
        assert_eq!(body(Marker::Build, &facts), None);
        assert_eq!(body(Marker::Date, &facts), None);
        assert_eq!(body(Marker::Version, &facts).as_deref(), Some("0.4.0"));
    }
}
