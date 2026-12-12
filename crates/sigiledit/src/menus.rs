// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The menu bar (1.11): File, Edit, View, Plan, Tools, Window and Help, with
//! the items and shortcuts of the design overview's Menus table.
//!
//! `ui/app-window.slint` declares the menus, as Slint's `MenuBar` needs them
//! written out in the window. [`MENU_BAR`] is the same table as data: the
//! UI tests open every menu and check it against this table, so the two
//! cannot drift apart.
//!
//! Shortcuts are written as the design writes them, for Windows. Slint maps
//! Ctrl to Cmd on macOS (1.6), so one shortcut serves both platforms.
//!
//! The web build leaves out *Agent Access (MCP)…* and Window › Job
//! History, as it has no agent access and no headless runs, and disables File › Private Dictionaries…, which it cannot open,
//! and File › De-identify…, as it keeps no app data folder for the saved
//! replacement values and writes no de-identified copies ([`OnWeb`]). [`menu_bar`] gives the bar as each build shows it.

use slint::Keys;

/// One dropdown menu in the menu bar.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Menu {
    /// The menu's title in the menu bar.
    pub title: &'static str,
    /// The menu's items, in groups divided by separators.
    pub groups: &'static [&'static [Item]],
}

/// One item of a dropdown menu.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Item {
    /// The item's title, which is also its accessible name.
    pub title: &'static str,
    /// The shortcut as the design writes it for Windows, such as
    /// `"Ctrl+Shift+O"`, or `""` for none. See [`keys`].
    pub shortcut: &'static str,
    /// Whether the item works yet. Items for features that are not built
    /// exist but are disabled.
    pub enabled: bool,
    /// Whether the item is built but enabled only while there is something
    /// for it to do, such as Edit › Undo. It is disabled in a new window.
    pub stateful: bool,
    /// Whether the item opens a submenu.
    pub submenu: bool,
    /// The items of its submenu, in order; empty for a submenu whose items
    /// are not built, and for an item that opens none.
    pub submenu_items: &'static [Item],
    /// How the web build shows the item.
    pub on_web: OnWeb,
}

/// How the web build shows a menu item.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OnWeb {
    /// As the desktop build does.
    Shown,
    /// Shown, but always disabled.
    Disabled,
    /// Not at all.
    Absent,
}

impl Menu {
    /// The menu's items in order, without the separators.
    pub fn items(&self) -> impl Iterator<Item = &'static Item> + use<> {
        self.groups.iter().flat_map(|group| group.iter())
    }
}

/// An item for a feature that is not built yet: shown, but disabled.
const fn later(title: &'static str, shortcut: &'static str) -> Item {
    Item {
        title,
        shortcut,
        enabled: false,
        stateful: false,
        submenu: false,
        submenu_items: &[],
        on_web: OnWeb::Shown,
    }
}

/// `item`, shown by the web build as `on_web` says.
const fn on_web(on_web: OnWeb, item: Item) -> Item {
    Item { on_web, ..item }
}

/// An item that works now.
const fn built(title: &'static str, shortcut: &'static str) -> Item {
    Item {
        title,
        shortcut,
        enabled: true,
        stateful: false,
        submenu: false,
        submenu_items: &[],
        on_web: OnWeb::Shown,
    }
}

/// An item that works now, enabled only while there is something for it to
/// do: disabled in a new window.
const fn when_available(title: &'static str, shortcut: &'static str) -> Item {
    Item {
        title,
        shortcut,
        enabled: false,
        stateful: true,
        submenu: false,
        submenu_items: &[],
        on_web: OnWeb::Shown,
    }
}

/// The menu bar, menu by menu, as in the design overview's Menus table.
pub const MENU_BAR: &[Menu] = &[
    Menu {
        title: "File",
        groups: &[
            &[
                built("Open File…", "Ctrl+O"),
                built("Open Folder…", "Ctrl+Shift+O"),
                built("Open DICOMDIR…", ""),
                Item {
                    submenu: true,
                    ..later("Open Recent", "")
                },
                on_web(OnWeb::Disabled, built("Private Dictionaries…", "")),
            ],
            &[
                when_available("Save", "Ctrl+S"),
                when_available("Write Copies…", "Ctrl+Shift+S"),
                when_available("Dry Run…", ""),
                when_available("Export Change Log…", ""),
                on_web(OnWeb::Disabled, when_available("De-identify…", "")),
            ],
            &[later("Close Patient", "Ctrl+W")],
        ],
    },
    Menu {
        title: "Edit",
        groups: &[
            &[
                when_available("Undo", "Ctrl+Z"),
                when_available("Redo", "Ctrl+Y"),
            ],
            &[
                when_available("Edit Value", "Enter"),
                when_available("Add Element…", "Ins"),
                when_available("Add Missing Attributes…", ""),
                when_available("Delete Element", "Del"),
                when_available("Copy", "Ctrl+C"),
                when_available("Paste", "Ctrl+V"),
                when_available("Add Item", "Ctrl+Shift+Ins"),
                when_available("Remove Item", "Ctrl+Shift+Del"),
                when_available("Move Item Up", "Alt+Up"),
                when_available("Move Item Down", "Alt+Down"),
            ],
            &[
                built("Search Tags", "Ctrl+F"),
                built("Find in All Files…", "Ctrl+Shift+F"),
                built("Find and Replace…", "Ctrl+H"),
                when_available("Bulk Edit Selection…", ""),
                when_available("Switch File to UTF-8…", ""),
            ],
        ],
    },
    Menu {
        title: "View",
        groups: &[
            &[
                later("Tag Tree", "Ctrl+1"),
                built("Graphics", "Ctrl+2"),
                when_available("Beam's-Eye View", "Ctrl+3"),
                built("Compliance", "Ctrl+4"),
            ],
            &[
                built("Patient Panel", "Ctrl+B"),
                built("Inspector Panel", "Ctrl+I"),
                built("Auto-open Tag Info", ""),
            ],
            &[
                built("Expand All Sequences", ""),
                built("Collapse All Sequences", ""),
                built("Compare Files…", ""),
                when_available("Reference Graph", ""),
            ],
            &[
                built("Dark Theme", ""),
                built("Light Theme", ""),
                built("Match System Theme", ""),
            ],
        ],
    },
    Menu {
        title: "Plan",
        groups: &[&[
            later("Set Beam Angles…", ""),
            later("Shift Isocenter…", ""),
            later("Scale MU…", ""),
            later("Rename Structure…", ""),
        ]],
    },
    Menu {
        title: "Tools",
        groups: &[
            &[
                built("Check Compliance…", "F7"),
                Item {
                    submenu: true,
                    submenu_items: &PROFILE_ITEMS,
                    ..built("Compliance Profiles", "")
                },
                when_available("Check References…", ""),
            ],
            &[
                when_available("Regenerate UIDs…", ""),
                when_available("Rebuild DICOMDIR…", ""),
            ],
            &[
                when_available("Merge Patients…", ""),
                when_available("Split Patient…", ""),
                when_available("Move Files to Patient…", ""),
            ],
            &[
                on_web(OnWeb::Absent, built("Agent Access (MCP)…", "")),
                later("Settings…", "Ctrl+,"),
            ],
        ],
    },
    Menu {
        title: "Window",
        groups: &[&[
            on_web(OnWeb::Absent, built("Job History", "")),
            built("Reset Panel Layout", ""),
            built("Minimize", ""),
        ]],
    },
    Menu {
        title: "Help",
        groups: &[&[
            later("DICOM Dictionary", "F1"),
            later("Keyboard Shortcuts", ""),
            built("Not for Clinical Use Statement", ""),
            built("About SigilEdit", ""),
        ]],
    },
];

/// A menu as one build shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShownMenu {
    /// The menu's title in the menu bar.
    pub title: &'static str,
    /// The menu's items, in groups divided by separators; no group is
    /// empty.
    pub groups: Vec<Vec<Item>>,
}

/// The menu bar as the desktop build shows it (`web` false), or the web
/// build (`web` true): [`MENU_BAR`], with each item as [`Item::on_web`]
/// says in the web build. A group left with no item is dropped, with its
/// separator.
pub fn menu_bar(web: bool) -> Vec<ShownMenu> {
    MENU_BAR
        .iter()
        .map(|menu| ShownMenu {
            title: menu.title,
            groups: menu
                .groups
                .iter()
                .map(|group| {
                    group
                        .iter()
                        .filter_map(|&item| match (web, item.on_web) {
                            (true, OnWeb::Absent) => None,
                            (true, OnWeb::Disabled) => Some(Item {
                                enabled: false,
                                ..item
                            }),
                            _ => Some(item),
                        })
                        .collect::<Vec<_>>()
                })
                .filter(|group| !group.is_empty())
                .collect(),
        })
        .collect()
}

/// Tools › Compliance Profiles: one item per IHE-RO profile offered
/// (13.1), in the order of [`sigiledit_standard::Profile::ALL`], each ticked
/// while its rules are checked and switched on or off by itself. CDEB and
/// TDW-II are not offered.
pub const PROFILE_ITEMS: [Item; 3] = [
    built("BRTO-II", ""),
    built("MMRO-III", ""),
    built("TPPC", ""),
];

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
    // History are absent from its menus. Private Dictionaries… and
    // De-identify… are disabled there. The desktop's menus are the whole
    // table.
    #[test]
    fn the_web_build_leaves_out_agent_access() {
        let desktop = shown(false);
        let web = shown(true);
        let agent = ("Tools › Agent Access (MCP)…".to_owned(), true);
        let jobs = ("Window › Job History".to_owned(), true);
        assert!(desktop.contains(&agent));
        assert!(desktop.contains(&jobs));
        assert!(!web.iter().any(|(title, _)| title == &agent.0));
        assert!(!web.iter().any(|(title, _)| title == &jobs.0));
        let changed: Vec<_> = desktop.iter().filter(|item| !web.contains(item)).collect();
        assert_eq!(
            changed,
            [
                &("File › Private Dictionaries…".to_owned(), true),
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
        assert_eq!(desktop.len(), web.len() + 2);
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
                "Edit › Search Tags",
                "Edit › Find in All Files…",
                "Edit › Find and Replace…",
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
