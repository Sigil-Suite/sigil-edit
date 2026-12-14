// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The menu bar (1.11): File, Edit, View, Plan, Tools, Window and Help, with
//! the items and shortcuts of the design overview's Menus table.
//!
//! `ui/app-window.slint` declares the menus, as Slint's `MenuBar` needs them
//! written out in the window. [`MENU_BAR`] is the same table as data, kept in
//! `sigiledit-facts` so that the Instructions for Use (`tools/ifu`) list it
//! too: the UI tests open every menu and check it against this table, so the
//! window, the table and the IFU cannot drift apart.
//!
//! Shortcuts are written as the design writes them, for Windows. Slint maps
//! Ctrl to Cmd on macOS (1.6), so one shortcut serves both platforms.
//!
//! The web build leaves out *Agent Access (MCP)…* and Window › Job
//! History, as it has no agent access and no headless runs, and File ›
//! Exit, as a page cannot quit; it disables File › Private Dictionaries…, which it cannot open,
//! and File › De-identify…, as it keeps no app data folder for the saved
//! replacement values and writes no de-identified copies ([`OnWeb`]). [`menu_bar`] gives the bar as each build shows it.

use slint::Keys;

pub use sigiledit_facts::menus::{
    GRAPH_OPEN_VIEW_SHORTCUTS, Item, MENU_BAR, Menu, OnWeb, PROFILE_ITEMS, ShownMenu, menu_bar,
};

/// The keys of a shortcut written as the design writes it, such as
/// `"Ctrl+Shift+O"`, `"F7"` or `"Ctrl+,"`: modifiers and a key joined by
/// `+`. Ctrl becomes Slint's Control modifier, which is Cmd on macOS.
/// Returns `None` for `""` and for anything that is not a shortcut.
pub fn keys(shortcut: &str) -> Option<Keys> {
    if shortcut.is_empty() {
        return None;
    }
    // The key comes last and may itself be "+", as in "Ctrl++".
    let (modifiers, key) = match shortcut.strip_suffix("++") {
        Some(modifiers) => (modifiers, "+"),
        None => match shortcut.rsplit_once('+') {
            Some((modifiers, key)) => (modifiers, key),
            None => ("", shortcut),
        },
    };
    let mut parts = Vec::new();
    if !modifiers.is_empty() {
        for modifier in modifiers.split('+') {
            parts.push(match modifier {
                "Ctrl" => "Control",
                "Shift" => "Shift",
                "Alt" => "Alt",
                _ => return None,
            });
        }
    }
    parts.push(match key {
        "Enter" => "Return",
        "Ins" => "Insert",
        "Del" => "Delete",
        "Up" => "UpArrow",
        "Down" => "DownArrow",
        "" | "Ctrl" | "Shift" | "Alt" => return None,
        key => key,
    });
    Keys::from_parts(parts).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    /// Each item of `menu_bar(web)`, as `Menu › Item`, with whether it is
    /// enabled.
    fn shown(web: bool) -> Vec<(String, bool)> {
        menu_bar(web)
            .iter()
            .flat_map(|menu| {
                menu.groups
                    .iter()
                    .flatten()
                    .map(move |item| (format!("{} › {}", menu.title, item.title), item.enabled))
            })
            .collect()
    }

    // The web build has no agent access: Agent Access (MCP)… and Job
    // History are absent from its menus, and so is File › Exit (story
    // 1046), as a page cannot quit. Private Dictionaries… and De-identify…
    // are disabled there. The desktop's menus are the whole table.
    #[test]
    fn the_web_build_leaves_out_agent_access() {
        let desktop = shown(false);
        let web = shown(true);
        let agent = ("Tools › Agent Access (MCP)…".to_owned(), true);
        let jobs = ("Window › Job History".to_owned(), true);
        let exit = ("File › Exit".to_owned(), true);
        assert!(desktop.contains(&exit));
        assert!(!web.iter().any(|(title, _)| title == &exit.0));
        assert!(desktop.contains(&agent));
        assert!(desktop.contains(&jobs));
        assert!(!web.iter().any(|(title, _)| title == &agent.0));
        assert!(!web.iter().any(|(title, _)| title == &jobs.0));
        let changed: Vec<_> = desktop.iter().filter(|item| !web.contains(item)).collect();
        assert_eq!(
            changed,
            [
                &("File › Private Dictionaries…".to_owned(), true),
                &exit,
                &agent,
                &jobs
            ]
        );
        assert!(web.contains(&("File › Private Dictionaries…".to_owned(), false)));
        assert!(web.contains(&("File › De-identify…".to_owned(), false)));
        let deidentify = MENU_BAR[0]
            .items()
            .find(|item| item.title == "De-identify…")
            .expect("De-identify… is in the File menu");
        assert_eq!(deidentify.on_web, OnWeb::Disabled);
        assert_eq!(desktop.len(), web.len() + 3);
        for (menu, shown) in MENU_BAR.iter().zip(menu_bar(false)) {
            let groups: Vec<Vec<Item>> = menu.groups.iter().map(|g| g.to_vec()).collect();
            assert_eq!(shown.groups, groups, "the desktop's {} menu", menu.title);
        }
        assert!(
            menu_bar(true)
                .iter()
                .all(|menu| menu.groups.iter().all(|group| !group.is_empty()))
        );
    }

    // Bug 1035: with the graph closed Ctrl+1 to Ctrl+4 are the four tabs
    // and Ctrl+5 opens the graph; with it open, Ctrl+1 to Ctrl+5 are the
    // five tabs in the row's order. Each is a View item.
    #[test]
    fn the_view_shortcuts_follow_the_tab_row() {
        let view = MENU_BAR.iter().find(|menu| menu.title == "View").unwrap();
        let closed: Vec<(&str, &str)> = view
            .items()
            .filter(|item| item.shortcut.starts_with("Ctrl+") && item.shortcut.len() == 6)
            .filter(|item| item.shortcut[5..].parse::<u8>().is_ok())
            .map(|item| (item.title, item.shortcut))
            .collect();
        assert_eq!(
            closed,
            [
                ("Tag Tree", "Ctrl+1"),
                ("Graphics", "Ctrl+2"),
                ("Beam's-Eye View", "Ctrl+3"),
                ("Compliance", "Ctrl+4"),
                ("Reference Graph", "Ctrl+5"),
            ]
        );
        let open: Vec<&str> = GRAPH_OPEN_VIEW_SHORTCUTS
            .iter()
            .map(|(_, keys)| *keys)
            .collect();
        assert_eq!(open, ["Ctrl+1", "Ctrl+2", "Ctrl+3", "Ctrl+4", "Ctrl+5"]);
        for (title, _) in GRAPH_OPEN_VIEW_SHORTCUTS {
            assert!(view.items().any(|item| item.title == *title), "{title}");
        }
    }

    #[test]
    fn has_the_seven_menus_in_order() {
        let titles: Vec<_> = MENU_BAR.iter().map(|menu| menu.title).collect();
        assert_eq!(
            titles,
            ["File", "Edit", "View", "Plan", "Tools", "Window", "Help"]
        );
    }

    #[test]
    fn every_item_has_a_name_unique_in_its_menu() {
        for menu in MENU_BAR {
            let mut seen = HashSet::new();
            for item in menu.items() {
                assert!(!item.title.trim().is_empty(), "an item in {}", menu.title);
                assert!(seen.insert(item.title), "{} › {}", menu.title, item.title);
            }
        }
    }

    #[test]
    fn no_menu_has_an_empty_group() {
        for menu in MENU_BAR {
            assert!(
                menu.groups.iter().all(|group| !group.is_empty()),
                "{}",
                menu.title
            );
        }
    }

    #[test]
    fn every_shortcut_is_valid_and_used_once() {
        let mut seen = HashSet::new();
        for item in MENU_BAR.iter().flat_map(Menu::items) {
            if item.shortcut.is_empty() {
                continue;
            }
            assert!(
                keys(item.shortcut).is_some(),
                "{}: {}",
                item.title,
                item.shortcut
            );
            assert!(
                seen.insert(item.shortcut),
                "{} is used twice",
                item.shortcut
            );
        }
    }

    #[test]
    fn only_the_built_items_are_enabled() {
        let enabled: Vec<_> = MENU_BAR
            .iter()
            .flat_map(|menu| menu.items().map(move |item| (menu.title, item)))
            .filter(|(_, item)| item.enabled)
            .map(|(menu, item)| format!("{menu} › {}", item.title))
            .collect();
        assert_eq!(
            enabled,
            [
                "File › Open File…",
                "File › Open Folder…",
                "File › Open DICOMDIR…",
                "File › Private Dictionaries…",
                "File › Exit",
                "Edit › Search Tags",
                "Edit › Find in All Files…",
                "Edit › Find and Replace…",
                "View › Tag Tree",
                "View › Graphics",
                "View › Compliance",
                "View › Patient Panel",
                "View › Inspector Panel",
                "View › Auto-open Tag Info",
                "View › Expand All Sequences",
                "View › Collapse All Sequences",
                "View › Compare Files…",
                "View › Dark Theme",
                "View › Light Theme",
                "View › Match System Theme",
                "Tools › Check Compliance…",
                "Tools › Compliance Profiles",
                "Tools › Agent Access (MCP)…",
                "Window › Job History",
                "Window › Reset Panel Layout",
                "Window › Minimize",
                "Help › Instructions for Use",
                "Help › Not for Clinical Use Statement",
                "Help › About SigilEdit",
            ]
        );
    }

    #[test]
    fn save_write_copies_dry_run_change_log_export_de_identify_undo_redo_the_edit_commands_bulk_edit_the_utf8_switch_the_beams_eye_view_the_reference_graph_the_reference_check_and_the_patient_commands_are_the_items_enabled_by_state()
     {
        let stateful: Vec<_> = MENU_BAR
            .iter()
            .flat_map(|menu| menu.items().map(move |item| (menu.title, item)))
            .filter(|(_, item)| item.stateful)
            .map(|(menu, item)| format!("{menu} › {}", item.title))
            .collect();
        assert_eq!(
            stateful,
            [
                "File › Save",
                "File › Write Copies…",
                "File › Dry Run…",
                "File › Export Change Log…",
                "File › De-identify…",
                "File › Close Patient",
                "Edit › Undo",
                "Edit › Redo",
                "Edit › Edit Value",
                "Edit › Add Element…",
                "Edit › Add Missing Attributes…",
                "Edit › Delete Element",
                "Edit › Copy",
                "Edit › Paste",
                "Edit › Add Item",
                "Edit › Remove Item",
                "Edit › Move Item Up",
                "Edit › Move Item Down",
                "Edit › Bulk Edit Selection…",
                "Edit › Switch File to UTF-8…",
                "View › Beam's-Eye View",
                "View › Reference Graph",
                "Tools › Check References…",
                "Tools › Regenerate UIDs…",
                "Tools › Rebuild DICOMDIR…",
                "Tools › Merge Patients…",
                "Tools › Split Patient…",
                "Tools › Move Files to Patient…"
            ]
        );
        // Disabled in a new window, where there is nothing to undo.
        assert!(
            MENU_BAR
                .iter()
                .flat_map(Menu::items)
                .all(|item| !item.stateful || !item.enabled)
        );
    }

    #[test]
    fn open_recent_and_compliance_profiles_are_the_only_submenus() {
        let submenus: Vec<_> = MENU_BAR
            .iter()
            .flat_map(Menu::items)
            .filter(|item| item.submenu)
            .map(|item| item.title)
            .collect();
        assert_eq!(submenus, ["Open Recent", "Compliance Profiles"]);
        assert!(
            MENU_BAR
                .iter()
                .flat_map(Menu::items)
                .all(|item| item.submenu || item.submenu_items.is_empty())
        );
    }

    // @req-13.1 @unit: Tools › Compliance Profiles offers BRTO-II, MMRO-III
    // and TPPC, each enabled from the start, and not CDEB or TDW-II.
    #[test]
    fn compliance_profiles_offers_the_three_profiles() {
        let tools = MENU_BAR.iter().find(|menu| menu.title == "Tools").unwrap();
        let item = tools
            .items()
            .find(|item| item.title == "Compliance Profiles")
            .unwrap();
        assert!(item.enabled && !item.stateful);
        let titles: Vec<_> = item.submenu_items.iter().map(|item| item.title).collect();
        let ids: Vec<_> = sigiledit_standard::Profile::ALL
            .iter()
            .map(|profile| profile.id())
            .collect();
        assert_eq!(titles, ids);
        assert_eq!(titles, ["BRTO-II", "MMRO-III", "TPPC"]);
        assert!(!titles.contains(&"CDEB") && !titles.contains(&"TDW-II"));
        assert!(
            item.submenu_items
                .iter()
                .all(|item| item.enabled && !item.stateful && item.shortcut.is_empty())
        );
    }

    fn parts(shortcut: &str) -> Vec<String> {
        keys(shortcut)
            .expect("a valid shortcut")
            .to_parts()
            .map(str::to_owned)
            .collect()
    }

    fn slint_keys(parts: &[&str]) -> Keys {
        Keys::from_parts(parts.iter().copied()).expect("valid parts")
    }

    #[test]
    fn keys_maps_ctrl_to_control() {
        assert_eq!(keys("Ctrl+O"), Some(slint_keys(&["Control", "O"])));
        assert_eq!(parts("Ctrl+O"), ["Control", "o"]);
    }

    #[test]
    fn keys_reads_several_modifiers() {
        assert_eq!(
            keys("Ctrl+Shift+O"),
            Some(slint_keys(&["Control", "Shift", "O"]))
        );
    }

    #[test]
    fn keys_reads_the_design_key_names() {
        assert_eq!(keys("Enter"), Some(slint_keys(&["Return"])));
        assert_eq!(keys("Ins"), Some(slint_keys(&["Insert"])));
        assert_eq!(keys("Del"), Some(slint_keys(&["Delete"])));
        assert_eq!(keys("F7"), Some(slint_keys(&["F7"])));
        assert_eq!(keys("Alt+Up"), Some(slint_keys(&["Alt", "UpArrow"])));
        assert_eq!(keys("Alt+Down"), Some(slint_keys(&["Alt", "DownArrow"])));
        assert_eq!(keys("Alt+F4"), Some(slint_keys(&["Alt", "F4"])));
        assert_eq!(
            keys("Ctrl+Shift+Ins"),
            Some(slint_keys(&["Control", "Shift", "Insert"]))
        );
        assert_eq!(
            keys("Ctrl+Shift+Del"),
            Some(slint_keys(&["Control", "Shift", "Delete"]))
        );
    }

    #[test]
    fn keys_reads_symbol_keys() {
        assert_eq!(keys("Ctrl+,"), Some(slint_keys(&["Control", ","])));
        assert_eq!(keys("Ctrl+1"), Some(slint_keys(&["Control", "1"])));
        assert_eq!(keys("Ctrl++"), Some(slint_keys(&["Control", "+"])));
    }

    #[test]
    fn keys_rejects_what_is_not_a_shortcut() {
        assert_eq!(keys(""), None);
        assert_eq!(keys("Ctrl+"), None);
        assert_eq!(keys("Hyper+O"), None);
        assert_eq!(keys("Ctrl+Shift"), None);
    }
}
