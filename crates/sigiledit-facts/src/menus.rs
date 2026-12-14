// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The menu bar (1.11) as data: File, Edit, View, Plan, Tools, Window and
//! Help, with the items and shortcuts of the design overview's Menus table.
//!
//! The app (`crates/sigiledit/src/menus.rs`) re-exports this table: its UI
//! tests open every menu of `ui/app-window.slint` and check it against
//! [`MENU_BAR`], and the Instructions for Use (`tools/ifu`) list the menus
//! and shortcuts from it, so neither can drift from the window.
//!
//! Shortcuts are written as the design writes them, for Windows. Slint maps
//! Ctrl to Cmd on macOS (1.6), so one shortcut serves both platforms.
//!
//! The web build leaves out *Agent Access (MCP)…* and Window › Job
//! History, as it has no agent access and no headless runs, and File ›
//! Exit, as a page cannot quit; it disables File › Private Dictionaries…,
//! which it cannot open, and File › De-identify…, as it keeps no app data
//! folder for the saved replacement values and writes no de-identified
//! copies ([`OnWeb`]). [`menu_bar`] gives the bar as each build shows it.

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
            &[
                when_available("Close Patient", "Ctrl+W"),
                on_web(OnWeb::Absent, built("Exit", "Alt+F4")),
            ],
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
                built("Tag Tree", "Ctrl+1"),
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
                when_available("Reference Graph", "Ctrl+5"),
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
            built("Instructions for Use", ""),
            built("Not for Clinical Use Statement", ""),
            built("About SigilEdit", ""),
        ]],
    },
];

/// The View items' shortcuts while the reference graph's tab is open.
/// Ctrl+1 to Ctrl+5 are the view tabs in the order the view tab row shows
/// them: [`MENU_BAR`] gives them with the graph closed (Tag tree, Graphics,
/// Beam's-eye view, Compliance, then Ctrl+5 to open the graph); once it is
/// open its tab is the second and the tabs after it move up one. Slint's
/// shortcuts are fixed per item, so each item's shortcut follows the row.
pub const GRAPH_OPEN_VIEW_SHORTCUTS: &[(&str, &str)] = &[
    ("Tag Tree", "Ctrl+1"),
    ("Reference Graph", "Ctrl+2"),
    ("Graphics", "Ctrl+3"),
    ("Beam's-Eye View", "Ctrl+4"),
    ("Compliance", "Ctrl+5"),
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
/// (13.1), in the order of `sigiledit_standard::Profile::ALL`, each ticked
/// while its rules are checked and switched on or off by itself. CDEB and
/// TDW-II are not offered.
pub const PROFILE_ITEMS: [Item; 3] = [
    built("BRTO-II", ""),
    built("MMRO-III", ""),
    built("TPPC", ""),
];
