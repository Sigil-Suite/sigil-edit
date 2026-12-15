// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! SigilEdit, a local DICOM tag editor with RT-aware graphics.
//!
//! This crate is the app: the Slint UI over the core crates. It is the only
//! crate in the workspace that depends on Slint. The library builds the
//! first-launch statement and the workspace window, so tests can open them
//! headless; `main.rs` runs them.

pub mod about;
pub mod add_element;
pub mod add_missing;
#[cfg(not(target_arch = "wasm32"))]
pub mod agent;
pub mod arc_edit;
pub mod bulk_edit;
pub mod change_log;
pub mod check_references;
pub mod columns;
pub mod compare_view;
pub mod compliance_view;
pub mod deid_run;
pub mod deid_values;
pub mod deidentify;
pub mod disk;
pub mod dose_view;
pub mod drop;
pub mod edit_uid;
pub mod find_replace;
pub mod find_view;
pub mod graphics;
pub mod ifu;
pub mod inspector_view;
#[cfg(not(target_arch = "wasm32"))]
pub mod job_history;
#[cfg(not(target_arch = "wasm32"))]
pub mod jobs;
pub mod launch;
pub mod layout;
pub mod links;
pub mod menus;
pub mod patient_commands;
pub mod patient_tree;
pub mod pending;
pub mod plan_view;
pub mod recolor_structure;
pub mod recovery;
pub mod reduced_motion;
pub mod reference_graph;
pub mod regenerate_uids;
pub mod rename_structure;
pub mod save_dialog;
pub mod scale_mu;
pub mod session;
pub mod settings;
pub mod shift_isocenter;
pub mod skipped;
pub mod statement;
pub mod structure_view;
pub mod tag_card;
pub mod tag_table;
pub mod theme;
pub mod value_editor;
#[cfg(target_arch = "wasm32")]
pub mod web;
pub mod web_fs;
pub mod web_support;
#[cfg(windows)]
pub mod windows_menus;
#[cfg(windows)]
pub mod windows_renderer;

#[cfg(test)]
mod test_support;

pub use launch::{Launch, launch, launch_with};
pub use session::{Loader, Opener, Picker, Session};

/// The Rust code Slint generates from `ui/`.
pub mod ui {
    #![allow(missing_docs)]
    slint::include_modules!();
}

use slint::{ComponentHandle, PlatformError};

use columns::{Column, ColumnWidths};
use layout::{PanelPrefs, Side};
use settings::{SettingsStore, SharedSettings, UiSettings};
use theme::ThemeChoice;
use ui::{AppWindow, LayoutRules, PanelSide, PanelWidths, SystemScheme, TagColumn, Tokens};

/// Creates the workspace window on the settings from `store`: see
/// [`build_workspace`]. Without a store, the window opens with the default
/// settings and nothing is written.
pub fn build_window(store: Option<SettingsStore>) -> Result<AppWindow, PlatformError> {
    build_workspace(SharedSettings::load(store))
}

/// Creates the workspace window: see [`build_session`], with the system's
/// file dialogs and files read in the background.
pub fn build_workspace(settings: SharedSettings) -> Result<AppWindow, PlatformError> {
    Ok(build_session(settings, Opener::default())?.into_window())
}

/// Creates the workspace window and its session, with the layout rules,
/// the menu commands, the theme and opening files connected, and the panel
/// sizes and theme from `settings` applied. `opener` says how File › Open
/// asks what to open and where files are read. The settings are saved,
/// whole, whenever the user finishes a drag, collapses or expands a panel,
/// resets the layout or chooses a theme.
pub fn build_session(settings: SharedSettings, opener: Opener) -> Result<Session, PlatformError> {
    // Before the window makes its menu bar (bug 1035).
    #[cfg(windows)]
    windows_menus::draw_in_window();
    let window = AppWindow::new()?;
    window.set_web(cfg!(target_arch = "wasm32"));
    window.set_about_text(about::ABOUT_TEXT.into());
    window.set_statement_text(statement::STATEMENT_TEXT.into());
    connect_layout_rules(&window);
    connect_menu_commands(&window);
    menus::connect_view_tabs(&window);
    apply_panels(&window, &settings.get());
    connect_theme(&window, settings.clone())?;

    let session_settings = settings.clone();
    let weak = window.as_weak();
    window.on_layout_changed(move || {
        let Some(window) = weak.upgrade() else {
            return;
        };
        let prefs = current_settings(&window).panel_prefs();
        settings.update(|settings| settings.set_panel_prefs(prefs));
    });

    Ok(Session::new(window, opener, session_settings))
}

/// The panel sizes and tag table column widths the window shows now, as
/// settings. Only those fields are read from the window; the others have
/// their defaults.
pub fn current_settings(window: &AppWindow) -> UiSettings {
    let columns = window.get_tag_columns();
    UiSettings {
        patient_width: window.get_patient_width(),
        inspector_width: window.get_inspector_width(),
        patient_collapsed: window.get_patient_collapsed(),
        inspector_collapsed: window.get_inspector_collapsed(),
        name_column_width: columns.name,
        vr_column_width: columns.vr,
        vm_column_width: columns.vm,
        length_column_width: columns.length,
        ..UiSettings::default()
    }
}

/// Connects the theme (1.12): the View menu's three theme items, the
/// moon/sun switch, and the operating system's theme for Match System, read
/// through a hidden [`SystemScheme`] component. The theme from `settings` is
/// in effect before the window is shown.
fn connect_theme(window: &AppWindow, settings: SharedSettings) -> Result<(), PlatformError> {
    let scheme = SystemScheme::new()?;
    window.set_system_dark(scheme.get_dark());
    let weak = window.as_weak();
    scheme.on_dark_changed(move |dark| {
        if let Some(window) = weak.upgrade() {
            window.set_system_dark(dark);
        }
    });

    let weak = window.as_weak();
    let choose = {
        let settings = settings.clone();
        move |choice: ThemeChoice| {
            let Some(window) = weak.upgrade() else {
                return;
            };
            settings.update(|settings| settings.theme = choice);
            show_theme(&window, choice);
        }
    };

    window.on_choose_theme({
        let choose = choose.clone();
        move |choice| choose(choice.into())
    });

    let weak = window.as_weak();
    window.on_toggle_dark_theme(move || {
        if let Some(window) = weak.upgrade() {
            choose(theme::switch_choice(window.get_dark_in_effect()));
        }
    });

    // The window holds this closure, which keeps the scheme component alive
    // for as long as the window; the scheme holds the window only weakly.
    let weak = window.as_weak();
    let theme_settings = settings.clone();
    window.on_theme_inputs_changed(move || {
        let _keep_alive = &scheme;
        if let Some(window) = weak.upgrade() {
            show_theme(&window, theme_settings.get().theme);
        }
    });

    show_theme(window, settings.get().theme);
    Ok(())
}

/// Shows `choice` in the window: the theme it resolves to now, the switch
/// and the View menu's ✓.
fn show_theme(window: &AppWindow, choice: ThemeChoice) {
    let dark = theme::resolve(choice, window.get_system_dark());
    theme::apply(&window.global::<Tokens>(), dark);
    window.set_dark_in_effect(dark);
    window.set_theme_choice(choice.into());
}

/// Applies the panel sizes and tag table column widths of `settings`, and
/// nothing else, to the window.
fn apply_panels(window: &AppWindow, settings: &UiSettings) {
    window.set_patient_width(settings.patient_width);
    window.set_inspector_width(settings.inspector_width);
    window.set_patient_collapsed(settings.patient_collapsed);
    window.set_inspector_collapsed(settings.inspector_collapsed);
    window.set_tag_columns(to_ui_columns(settings.panel_prefs().columns));
}

/// Column widths as the Slint UI holds them.
fn to_ui_columns(widths: ColumnWidths) -> ui::ColumnWidths {
    ui::ColumnWidths {
        name: widths.name,
        vr: widths.vr,
        vm: widths.vm,
        length: widths.length,
    }
}

/// Column widths from the Slint UI.
fn from_ui_columns(widths: ui::ColumnWidths) -> ColumnWidths {
    ColumnWidths {
        name: widths.name,
        vr: widths.vr,
        vm: widths.vm,
        length: widths.length,
    }
}

/// Connects the menu items that Rust carries out. The others are handled in
/// the Slint UI or are disabled until their feature is built.
fn connect_menu_commands(window: &AppWindow) {
    let weak = window.as_weak();
    window.on_reset_panel_layout(move || {
        let Some(window) = weak.upgrade() else {
            return;
        };
        apply_panels(&window, &UiSettings::default());
        window.invoke_layout_changed();
    });

    let weak = window.as_weak();
    window.on_minimize(move || {
        if let Some(window) = weak.upgrade() {
            window.window().set_minimized(true);
        }
    });
}

/// Connects the Slint `LayoutRules` global to [`layout`], where each rule is
/// defined once.
fn connect_layout_rules(window: &AppWindow) {
    let rules = window.global::<LayoutRules>();
    rules.on_fit(
        |window_width,
         patient_width,
         patient_collapsed,
         inspector_width,
         inspector_collapsed,
         inspector_unfolded| {
            let widths = layout::fit_with_fold(
                window_width,
                &PanelPrefs {
                    patient_width,
                    patient_collapsed,
                    inspector_width,
                    inspector_collapsed,
                    ..PanelPrefs::default()
                },
                layout::inspector_folded(window_width) && !inspector_unfolded,
            );
            PanelWidths {
                patient: widths.patient,
                tag: widths.tag,
                inspector: widths.inspector,
            }
        },
    );
    rules.on_drag_width(|side, start_width, dx, window_width, other_panel_width| {
        let side = match side {
            PanelSide::Patient => Side::Patient,
            PanelSide::Inspector => Side::Inspector,
        };
        layout::drag_width(side, start_width, dx, window_width, other_panel_width)
    });
    rules.on_header_overflows(layout::header_overflows);
    rules.on_inspector_folded(layout::inspector_folded);
    rules.on_fit_columns(|available, prefs, mins| {
        to_ui_columns(columns::fit(
            available,
            &from_ui_columns(prefs),
            &from_ui_columns(mins),
        ))
    });
    rules.on_drag_column(|column, dx, available, fitted, mins| {
        let column = match column {
            TagColumn::Name => Column::Name,
            TagColumn::Vr => Column::Vr,
            TagColumn::Vm => Column::Vm,
            TagColumn::Length => Column::Length,
        };
        columns::drag(
            column,
            &from_ui_columns(fitted),
            dx,
            available,
            &from_ui_columns(mins),
        )
    });
    rules.on_default_columns(|| to_ui_columns(ColumnWidths::default()));
}

#[cfg(test)]
mod tests {
    use super::*;
    use i_slint_backend_testing::ElementHandle;
    use i_slint_core::items::AccessibleRole;
    use slint::platform::{Key, PointerEventButton, WindowEvent};
    use slint::{LogicalSize, SharedString};
    use std::cell::{Cell, RefCell};
    use std::ops::ControlFlow;
    use std::rc::Rc;

    use crate::test_support::{BACKEND_READY, FakePicker, SessionDir, exists, find, open_session};

    /// A headless workspace window of the given size, with no settings file.
    fn open_window(width: f32, height: f32) -> AppWindow {
        // The testing backend is set up once per test thread.
        if !BACKEND_READY.replace(true) {
            i_slint_backend_testing::init_no_event_loop();
        }
        let window = build_window(None).expect("the window opens");
        window.window().set_size(LogicalSize::new(width, height));
        window.show().expect("the window shows");
        window
    }

    /// One row of an open dropdown menu, as drawn.
    #[derive(Debug, Clone, PartialEq)]
    enum Row {
        Separator,
        Item {
            title: String,
            shortcut: String,
            enabled: bool,
            checked: bool,
        },
    }

    /// Opens the menu bar's `menu` and reads its rows, each with the
    /// element of its title for clicking. The headless backend draws the
    /// menu bar in the window, as on Windows.
    fn open_menu(window: &AppWindow, menu: &str) -> Vec<(Row, Option<ElementHandle>)> {
        // Run the `changed` handlers for properties the test set directly,
        // as the event loop does before input.
        slint::platform::update_timers_and_animations();
        find(window, menu).mock_single_click(PointerEventButton::Left);
        menu_rows(window)
    }

    /// Opens `menu` and its submenu `item`, and reads the submenu's rows.
    fn open_submenu(
        window: &AppWindow,
        menu: &str,
        item: &str,
    ) -> Vec<(Row, Option<ElementHandle>)> {
        let rows = open_menu(window, menu);
        let count = rows.len();
        let title = rows
            .into_iter()
            .find_map(|(row, title)| match row {
                Row::Item { title: t, .. } if t == item => title,
                _ => None,
            })
            .unwrap_or_else(|| panic!("{menu} › {item}"));
        title.mock_single_click(PointerEventButton::Left);
        let rows = menu_rows(window);
        assert!(rows.len() > count, "{menu} › {item} opens a submenu");
        rows.into_iter().skip(count).collect()
    }

    /// The rows of every open dropdown menu, each with the element of its
    /// title for clicking.
    fn menu_rows(window: &AppWindow) -> Vec<(Row, Option<ElementHandle>)> {
        ElementHandle::find_by_element_type_name(window, "MenuItemBase")
            .map(|row| {
                let mut texts = Vec::new();
                row.visit_descendants(|element| {
                    if element.type_name().as_deref() == Some("Text") {
                        texts.push(element);
                    }
                    ControlFlow::<()>::Continue(())
                });
                let label = |element: &ElementHandle| {
                    element.accessible_label().unwrap_or_default().to_string()
                };
                let checked = texts.first().is_some_and(|text| label(text) == "✓");
                if checked {
                    texts.remove(0);
                }
                match texts.as_slice() {
                    [] => (Row::Separator, None),
                    [title, shortcut] => (
                        Row::Item {
                            title: label(title),
                            shortcut: label(shortcut),
                            enabled: title.computed_opacity() == 1.0,
                            checked,
                        },
                        Some(title.clone()),
                    ),
                    other => panic!(
                        "an unexpected menu row: {:?}",
                        other.iter().map(label).collect::<Vec<_>>()
                    ),
                }
            })
            .collect()
    }

    /// The rows of `menu` as `menus::menu_bar` gives them.
    fn expected_rows(menu: &menus::ShownMenu) -> Vec<Row> {
        let mut rows = Vec::new();
        for (index, group) in menu.groups.iter().enumerate() {
            if index > 0 {
                rows.push(Row::Separator);
            }
            for item in group.iter() {
                rows.push(Row::Item {
                    title: item.title.into(),
                    shortcut: menus::keys(item.shortcut)
                        .map(|keys| keys.to_string())
                        .unwrap_or_default(),
                    enabled: item.enabled,
                    checked: false,
                });
            }
        }
        rows
    }

    /// Clicks the open `menu`'s title again, which closes it.
    fn close_menu(window: &AppWindow, menu: &str) {
        find(window, menu).mock_single_click(PointerEventButton::Left);
    }

    /// Opens `menu` and finds its row titled `item`, leaving the menu open.
    fn find_row(window: &AppWindow, menu: &str, item: &str) -> (Row, ElementHandle) {
        open_menu(window, menu)
            .into_iter()
            .find_map(|(row, title)| match &row {
                Row::Item { title: t, .. } if t == item => Some((row.clone(), title?)),
                _ => None,
            })
            .unwrap_or_else(|| panic!("{menu} › {item}"))
    }

    /// Whether `menu` › `item` shows a ✓.
    fn is_ticked(window: &AppWindow, menu: &str, item: &str) -> bool {
        let (row, _) = find_row(window, menu, item);
        close_menu(window, menu);
        matches!(row, Row::Item { checked: true, .. })
    }

    /// Opens `menu` and clicks `item`, which closes the menu.
    fn choose(window: &AppWindow, menu: &str, item: &str) {
        find_row(window, menu, item)
            .1
            .mock_single_click(PointerEventButton::Left);
    }

    /// Presses Control (Cmd on macOS) and `key` together.
    fn press_ctrl(window: &AppWindow, key: char) {
        let control = SharedString::from(Key::Control);
        let key = SharedString::from(key.to_string());
        for event in [
            WindowEvent::KeyPressed {
                text: control.clone(),
            },
            WindowEvent::KeyPressed { text: key.clone() },
            WindowEvent::KeyReleased { text: key },
            WindowEvent::KeyReleased { text: control },
        ] {
            window.window().dispatch_event(event);
        }
    }

    fn count_layout_changes(window: &AppWindow) -> Rc<Cell<i32>> {
        let changes = Rc::new(Cell::new(0));
        window.on_layout_changed({
            let changes = changes.clone();
            move || changes.set(changes.get() + 1)
        });
        changes
    }

    // The desktop build's menus, and the web build's, which leave out
    // Agent Access (MCP)….
    #[test]
    fn menu_bar_matches_the_menus_table() {
        for (web, menu) in [false, true].into_iter().flat_map(|web| {
            menus::menu_bar(web)
                .into_iter()
                .map(move |menu| (web, menu))
        }) {
            let window = open_window(1024.0, 700.0);
            window.set_web(web);
            let rows: Vec<_> = open_menu(&window, menu.title)
                .into_iter()
                .map(|(row, _)| match row {
                    // The ✓ shows state, which other tests check.
                    Row::Item {
                        title,
                        shortcut,
                        enabled,
                        ..
                    } => Row::Item {
                        title,
                        shortcut,
                        enabled,
                        checked: false,
                    },
                    separator => separator,
                })
                .collect();
            assert_eq!(
                rows,
                expected_rows(&menu),
                "the {} menu, web {web}",
                menu.title
            );
        }
    }

    /// The items of `menu` › `item`'s submenu as `menus::MENU_BAR` gives
    /// them.
    fn expected_submenu(menu: &str, item: &str) -> Vec<Row> {
        menus::MENU_BAR
            .iter()
            .find(|m| m.title == menu)
            .and_then(|m| m.items().find(|i| i.title == item))
            .unwrap()
            .submenu_items
            .iter()
            .map(|item| Row::Item {
                title: item.title.into(),
                shortcut: String::new(),
                enabled: item.enabled,
                checked: false,
            })
            .collect()
    }

    /// The ✓ of each item of `menu` › `submenu`, by title.
    fn submenu_ticks(window: &AppWindow, menu: &str, submenu: &str) -> Vec<(String, bool)> {
        let ticks = open_submenu(window, menu, submenu)
            .into_iter()
            .filter_map(|(row, _)| match row {
                Row::Item { title, checked, .. } => Some((title, checked)),
                Row::Separator => None,
            })
            .collect();
        close_menu(window, menu);
        ticks
    }

    // @req-13.1: Tools › Compliance Profiles lists BRTO-II, MMRO-III and
    // TPPC, as the menus table does, and each is switched on and off by
    // itself; CDEB and TDW-II are not offered.
    #[test]
    fn compliance_profiles_switch_each_profile_by_itself() {
        let window = open_window(1024.0, 700.0);
        let rows: Vec<Row> = open_submenu(&window, "Tools", "Compliance Profiles")
            .into_iter()
            .map(|(row, _)| row)
            .collect();
        assert_eq!(
            rows,
            expected_submenu("Tools", "Compliance Profiles"),
            "nothing is ticked on first run"
        );
        close_menu(&window, "Tools");
        let profile = |window: &AppWindow, title: &str| {
            let item = open_submenu(window, "Tools", "Compliance Profiles")
                .into_iter()
                .find_map(|(row, element)| match row {
                    Row::Item { title: t, .. } if t == title => element,
                    _ => None,
                })
                .unwrap_or_else(|| panic!("{title}"));
            item.mock_single_click(PointerEventButton::Left);
            slint::platform::update_timers_and_animations();
        };
        let ticked = |window: &AppWindow| -> Vec<String> {
            submenu_ticks(window, "Tools", "Compliance Profiles")
                .into_iter()
                .filter(|(_, ticked)| *ticked)
                .map(|(title, _)| title)
                .collect()
        };
        // The session behind the window keeps the selection and ticks the
        // items from it.
        profile(&window, "TPPC");
        assert_eq!(ticked(&window), ["TPPC"]);
        profile(&window, "BRTO-II");
        assert_eq!(ticked(&window), ["BRTO-II", "TPPC"]);
        profile(&window, "TPPC");
        assert_eq!(ticked(&window), ["BRTO-II"]);
        profile(&window, "MMRO-III");
        assert_eq!(ticked(&window), ["BRTO-II", "MMRO-III"]);
        assert!(window.get_brto_ii_ticked() && window.get_mmro_iii_ticked());
        assert!(!window.get_tppc_ticked());
        let titles: Vec<String> = submenu_ticks(&window, "Tools", "Compliance Profiles")
            .into_iter()
            .map(|(title, _)| title)
            .collect();
        assert!(!titles.iter().any(|t| t == "CDEB" || t == "TDW-II"));
    }

    // Story 1047: the Compliance view's Check menu and Tools › Compliance
    // Profiles show one selection: a profile ticked in either is ticked in
    // the other.
    #[test]
    fn the_check_menu_and_tools_compliance_profiles_show_one_selection() {
        let dir = SessionDir::new("check-menu-and-tools");
        let session = open_session(Rc::default());
        session.open_paths(vec![dir.path("patient")]);
        let window = session.window();
        window.invoke_open_compliance();
        let check_row = |window: &AppWindow, id: &str| -> ElementHandle {
            ElementHandle::find_by_accessible_label(window, "Check")
                .find(|e| e.accessible_role() == Some(AccessibleRole::Button))
                .expect("the Check menu button")
                .mock_single_click(PointerEventButton::Left);
            slint::platform::update_timers_and_animations();
            ElementHandle::find_by_accessible_label(window, id)
                .find(|e| e.accessible_role() == Some(AccessibleRole::Checkbox))
                .unwrap_or_else(|| panic!("the Check menu's {id} row"))
        };
        let close_popup = |window: &AppWindow| {
            let escape = SharedString::from(Key::Escape);
            window.window().dispatch_event(WindowEvent::KeyPressed {
                text: escape.clone(),
            });
            window
                .window()
                .dispatch_event(WindowEvent::KeyReleased { text: escape });
            slint::platform::update_timers_and_animations();
        };
        let in_check_menu = |window: &AppWindow| -> Vec<String> {
            ["BRTO-II", "MMRO-III", "TPPC"]
                .into_iter()
                .filter(|id| {
                    let ticked = check_row(window, id).accessible_checked() == Some(true);
                    close_popup(window);
                    ticked
                })
                .map(str::to_owned)
                .collect()
        };
        let in_tools = |window: &AppWindow| -> Vec<String> {
            submenu_ticks(window, "Tools", "Compliance Profiles")
                .into_iter()
                .filter(|(_, ticked)| *ticked)
                .map(|(title, _)| title)
                .collect()
        };
        assert!(in_check_menu(window).is_empty());
        assert!(in_tools(window).is_empty());
        // Ticked in the Check menu: Tools follows.
        for id in ["MMRO-III", "BRTO-II"] {
            check_row(window, id).mock_single_click(PointerEventButton::Left);
            slint::platform::update_timers_and_animations();
            close_popup(window);
        }
        assert_eq!(in_tools(window), ["BRTO-II", "MMRO-III"]);
        assert_eq!(in_check_menu(window), ["BRTO-II", "MMRO-III"]);
        // Ticked and unticked in Tools: the Check menu follows.
        for title in ["TPPC", "MMRO-III"] {
            let item = open_submenu(window, "Tools", "Compliance Profiles")
                .into_iter()
                .find_map(|(row, element)| match row {
                    Row::Item { title: t, .. } if t == title => element,
                    _ => None,
                })
                .unwrap_or_else(|| panic!("{title}"));
            item.mock_single_click(PointerEventButton::Left);
            slint::platform::update_timers_and_animations();
        }
        assert_eq!(in_tools(window), ["BRTO-II", "TPPC"]);
        assert_eq!(in_check_menu(window), ["BRTO-II", "TPPC"]);
        assert_eq!(
            session.compliance_profiles(),
            [
                sigiledit_model::Profile::BrtoIi,
                sigiledit_model::Profile::Tppc
            ]
            .into_iter()
            .collect()
        );
    }

    // Bug 1035: a disabled item is drawn, greyed, not left out: in both
    // themes, every row of Edit and Tools has its title, at its size, and
    // a disabled one at half opacity. On Windows the menu bar is drawn in the
    // window too (`windows_menus`); its pixels are checked by
    // `tests/integration_windows_menu_bar.rs`.
    #[test]
    fn disabled_items_are_drawn_greyed_in_both_themes() {
        let window = open_window(1440.0, 900.0);
        for dark in [true, false] {
            window.set_dark_in_effect(dark);
            for menu in ["Edit", "Tools"] {
                let rows = open_menu(&window, menu);
                let mut disabled = 0;
                for (row, title) in rows {
                    let Row::Item {
                        title: name,
                        enabled,
                        ..
                    } = row
                    else {
                        continue;
                    };
                    let title = title.expect("a title to draw");
                    assert!(
                        title.size().width > 0.0 && title.size().height > 0.0,
                        "{menu} › {name}, dark {dark}"
                    );
                    let opacity = title.computed_opacity();
                    if enabled {
                        assert_eq!(opacity, 1.0, "{menu} › {name}");
                    } else {
                        disabled += 1;
                        assert_eq!(opacity, 0.5, "{menu} › {name}, dark {dark}");
                    }
                }
                assert!(disabled > 0, "{menu} has disabled items in a new window");
                close_menu(&window, menu);
            }
        }
    }

    // Bug 1035: the dialogs' close buttons use ×, which IBM Plex Sans has;
    // ✕ (U+2715) drew as a missing-glyph box.
    #[test]
    fn close_buttons_use_a_glyph_the_font_has() {
        for (name, source) in [
            (
                "save-dialog.slint",
                include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/ui/save-dialog.slint")),
            ),
            (
                "de-identify.slint",
                include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/ui/de-identify.slint")),
            ),
            (
                "app-window.slint",
                include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/ui/app-window.slint")),
            ),
            (
                "reference-graph.slint",
                include_str!(concat!(
                    env!("CARGO_MANIFEST_DIR"),
                    "/ui/reference-graph.slint"
                )),
            ),
        ] {
            assert!(!source.contains('\u{2715}'), "{name} has ✕");
        }
        for source in [
            include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/ui/save-dialog.slint")),
            include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/ui/de-identify.slint")),
        ] {
            assert!(source.contains("text: \"×\";"));
        }
    }

    /// Whether `menu` › `item` is enabled.
    fn is_enabled(window: &AppWindow, menu: &str, item: &str) -> bool {
        let (row, _) = find_row(window, menu, item);
        close_menu(window, menu);
        matches!(row, Row::Item { enabled: true, .. })
    }

    // @req-5.4 @req-6.3: View › Reference Graph and Tools › Check
    // References… are enabled while files are open.
    #[test]
    fn the_reference_items_are_enabled_while_files_are_open() {
        let window = open_window(1024.0, 700.0);
        assert!(!is_enabled(&window, "View", "Reference Graph"));
        assert!(!is_enabled(&window, "Tools", "Check References…"));
        window.set_has_files(true);
        assert!(is_enabled(&window, "View", "Reference Graph"));
        assert!(is_enabled(&window, "Tools", "Check References…"));
    }

    // The Edit items that act on the tag table's selected row are disabled
    // while the reference graph is in its place, so Del or Ins never acts
    // on a row the user cannot see.
    #[test]
    fn the_tag_table_items_are_disabled_while_the_reference_graph_is_shown() {
        let window = open_window(1024.0, 700.0);
        window.set_can_edit_value(true);
        window.set_can_delete_element(true);
        window.set_can_add_element(true);
        let items = ["Edit Value", "Delete Element", "Add Element…"];
        assert!(items.iter().all(|item| is_enabled(&window, "Edit", item)));
        window.set_graph_active(true);
        assert!(items.iter().all(|item| !is_enabled(&window, "Edit", item)));
        window.set_graph_active(false);
        assert!(items.iter().all(|item| is_enabled(&window, "Edit", item)));
    }

    // @req-13.3: View › Compliance and Ctrl+4, Tools › Check Compliance…
    // and F7 show the Compliance view; its Tag tree tab goes back.
    #[test]
    fn compliance_items_and_shortcuts_show_the_compliance_view() {
        let window = open_window(1024.0, 700.0);
        assert_eq!(window.get_main_view(), ui::MainView::Tags);
        choose(&window, "View", "Compliance");
        assert_eq!(window.get_main_view(), ui::MainView::Compliance);
        find(&window, "Tag tree").mock_single_click(PointerEventButton::Left);
        assert_eq!(window.get_main_view(), ui::MainView::Tags);

        press_ctrl(&window, '4');
        assert_eq!(window.get_main_view(), ui::MainView::Compliance);
        window.set_main_view(ui::MainView::Tags);

        choose(&window, "Tools", "Check Compliance…");
        assert_eq!(window.get_main_view(), ui::MainView::Compliance);
        window.set_main_view(ui::MainView::Tags);

        let f7 = SharedString::from(Key::F7);
        window
            .window()
            .dispatch_event(WindowEvent::KeyPressed { text: f7.clone() });
        window
            .window()
            .dispatch_event(WindowEvent::KeyReleased { text: f7 });
        assert_eq!(window.get_main_view(), ui::MainView::Compliance);
    }

    // @req-1.16 @req-1.18: View › Graphics and Ctrl+2 show the Graphics
    // tab, with the Layers panel and the four viewports, at the minimum
    // window in both themes; Beam's-Eye View is disabled with no plan open
    // (the beam's-eye view's own tests open one); its Tag tree tab goes
    // back. The renderer is a fake that draws a 3 × 2 image, so
    // the unit tier opens no real adapter; real rendering is the smoke
    // tier's.
    // The desktop's renderer start; the web build starts it otherwise.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn graphics_item_and_shortcut_show_the_graphics_tab() {
        let session = open_session(Rc::new(FakePicker::default()));
        let starts = Rc::new(Cell::new(0));
        let counted = starts.clone();
        session.set_renderer_start(Box::new(move || {
            counted.set(counted.get() + 1);
            Ok((
                None,
                sigiledit_render::RgbaImage {
                    width: 3,
                    height: 2,
                    pixels: vec![255; 3 * 2 * 4],
                },
            ))
        }));
        let window = session.window().clone_strong();
        assert!(matches!(
            find_row(&window, "View", "Beam's-Eye View").0,
            Row::Item { enabled: false, .. }
        ));
        close_menu(&window, "View");

        for dark in [false, true] {
            window.global::<Tokens>().set_dark(dark);
            choose(&window, "View", "Graphics");
            assert_eq!(window.get_main_view(), ui::MainView::Graphics);
            for label in [
                "Layers",
                "No image series open",
                "Axial view",
                "Coronal view",
                "Sagittal view",
                "3D view",
            ] {
                assert!(exists(&window, label), "{label}, dark {dark}");
            }
            assert!(!exists(&window, "No WebGPU"), "no panel on the desktop");
            let axial = find(&window, "Axial view");
            assert!(axial.size().height >= 260.0, "{:?}", axial.size());
            // The 3D view too (SE-76), on its own background in both
            // themes.
            let three_d = find(&window, "3D view");
            assert!(three_d.size().height >= 260.0, "{:?}", three_d.size());
            assert_eq!(
                window.global::<Tokens>().get_viewport_3d(),
                slint::Color::from_rgb_u8(0x06, 0x07, 0x0A)
            );
            let layers = find(&window, "Layers");
            assert_eq!(layers.size().width, 260.0);
            assert!(
                axial.absolute_position().x + axial.size().width * 2.0 <= 1024.0 + 2.0,
                "the grid fits beside the Layers panel"
            );

            find(&window, "Tag tree").mock_single_click(PointerEventButton::Left);
            assert_eq!(window.get_main_view(), ui::MainView::Tags);
            press_ctrl(&window, '2');
            assert_eq!(window.get_main_view(), ui::MainView::Graphics);
            window.set_main_view(ui::MainView::Tags);
        }

        // The renderer started once, the first time the tab opened; what it
        // drew is shown, and the status bar says nothing.
        assert_eq!(starts.get(), 1);
        assert_eq!(window.get_graphics_note(), "");
        let size = window.get_graphics_image().size();
        assert_eq!((size.width, size.height), (3, 2), "the slice is shown");
    }

    // @req-1.18: with no adapter at all, not even a software one, the
    // Graphics tab still opens, its viewports stay black, and the status
    // bar says graphics are not available.
    // The desktop's renderer start; the web build starts it otherwise.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn graphics_without_an_adapter_shows_the_unavailable_note() {
        let session = open_session(Rc::new(FakePicker::default()));
        session.set_renderer_start(Box::new(|| Err(sigiledit_render::RenderError::NoAdapter)));
        let window = session.window();
        choose(window, "View", "Graphics");
        assert_eq!(window.get_main_view(), ui::MainView::Graphics);
        assert_eq!(window.get_graphics_note(), graphics::UNAVAILABLE_NOTE);
        let size = window.get_graphics_image().size();
        assert_eq!((size.width, size.height), (0, 0), "nothing is shown");
        find(window, "Axial view");
        assert!(!exists(window, "No WebGPU"), "no panel on the desktop");
    }

    #[test]
    fn view_patient_panel_hides_and_shows_the_patient_panel() {
        let window = open_window(1440.0, 900.0);
        let changes = count_layout_changes(&window);
        assert!(is_ticked(&window, "View", "Patient Panel"));

        choose(&window, "View", "Patient Panel");
        assert!(window.get_patient_collapsed());
        assert_eq!(changes.get(), 1);
        assert!(!is_ticked(&window, "View", "Patient Panel"));

        press_ctrl(&window, 'b');
        assert!(!window.get_patient_collapsed());
        assert_eq!(changes.get(), 2);
    }

    #[test]
    fn view_inspector_panel_hides_and_shows_the_inspector() {
        let window = open_window(1440.0, 900.0);
        let changes = count_layout_changes(&window);

        press_ctrl(&window, 'i');
        assert!(window.get_inspector_collapsed());
        assert!(exists(&window, "Expand inspector"));

        choose(&window, "View", "Inspector Panel");
        assert!(!window.get_inspector_collapsed());
        assert_eq!(changes.get(), 2);
    }

    #[test]
    fn view_menu_ticks_follow_the_collapse_buttons() {
        let window = open_window(1440.0, 900.0);
        find(&window, "Collapse inspector").invoke_accessible_default_action();
        assert!(!is_ticked(&window, "View", "Inspector Panel"));

        let window = open_window(1440.0, 900.0);
        choose(&window, "View", "Inspector Panel");
        find(&window, "Expand inspector").invoke_accessible_default_action();
        assert!(is_ticked(&window, "View", "Inspector Panel"));
    }

    // A window that opens at its minimum width has the inspector folded to
    // its rail from the start, so View › Inspector Panel shows no ✓, and
    // choosing it opens the inspector, keeping the preference to show it,
    // rather than saving it collapsed.
    #[test]
    fn at_the_minimum_window_the_inspector_panel_item_starts_unticked() {
        let window = open_window(1024.0, 700.0);
        assert!(exists(&window, "Expand inspector"), "the rail is shown");
        assert!(!is_ticked(&window, "View", "Inspector Panel"));

        let changes = count_layout_changes(&window);
        choose(&window, "View", "Inspector Panel");
        assert!(!window.get_inspector_collapsed());
        assert_eq!(changes.get(), 0, "nothing to save");
        assert!(
            exists(&window, "Collapse inspector"),
            "the inspector is open"
        );
        assert!(is_ticked(&window, "View", "Inspector Panel"));
    }

    #[test]
    fn view_auto_open_tag_info_toggles_the_header_control() {
        let window = open_window(1440.0, 900.0);
        assert!(is_ticked(&window, "View", "Auto-open Tag Info"));

        choose(&window, "View", "Auto-open Tag Info");
        assert!(!window.get_auto_open_info());
        assert_eq!(
            find(&window, "Auto-open info").accessible_checked(),
            Some(false)
        );

        find(&window, "Auto-open info").invoke_accessible_default_action();
        assert!(is_ticked(&window, "View", "Auto-open Tag Info"));
    }

    #[test]
    fn disabled_items_ignore_their_shortcuts() {
        let window = open_window(1440.0, 900.0);
        let changes = count_layout_changes(&window);
        for key in ['s', 'w', 'z', '1'] {
            press_ctrl(&window, key);
        }
        assert_eq!(changes.get(), 0);
        assert_eq!(current_settings(&window), UiSettings::default());
    }

    #[test]
    fn window_reset_panel_layout_restores_the_default_sizes() {
        let window = open_window(1440.0, 900.0);
        window.set_patient_width(400.0);
        window.set_inspector_collapsed(true);
        window.set_tag_columns(ui::ColumnWidths {
            name: 300.0,
            vr: 60.0,
            vm: 30.0,
            length: 100.0,
        });
        let changes = count_layout_changes(&window);

        choose(&window, "Window", "Reset Panel Layout");

        assert_eq!(current_settings(&window), UiSettings::default());
        assert_eq!(
            window.get_tag_columns(),
            to_ui_columns(ColumnWidths::default())
        );
        assert_eq!(changes.get(), 1);
        assert!(is_ticked(&window, "View", "Inspector Panel"));
    }

    #[test]
    fn help_about_shows_the_about_text() {
        let window = open_window(1024.0, 700.0);
        assert!(!exists(&window, about::ABOUT_TEXT));

        choose(&window, "Help", "About SigilEdit");
        assert!(exists(&window, about::ABOUT_TEXT));

        find(&window, "Close").invoke_accessible_default_action();
        assert!(!exists(&window, about::ABOUT_TEXT));
    }

    #[test]
    fn escape_closes_the_about_box() {
        let window = open_window(1024.0, 700.0);
        choose(&window, "Help", "About SigilEdit");
        assert!(exists(&window, about::ABOUT_TEXT));

        press_escape(&window);
        assert!(!exists(&window, about::ABOUT_TEXT));
    }

    // Story 1052: Help › Instructions for Use opens this build's IFU, the
    // HTML file the build carries, written to the temporary folder and
    // handed to the system browser. A recording opener stands in for the
    // browser, so none opens. The web build's path, a new tab on the
    // `ifu.html` served beside the page, is `web_support`'s and `web`'s.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn help_instructions_for_use_opens_this_builds_ifu() {
        let links = Rc::new(crate::test_support::FakeLinks::default());
        let session = crate::test_support::open_session_with_links(Rc::default(), links.clone());
        let window = session.window();
        choose(window, "Help", "Instructions for Use");
        let opened = links.opened.borrow().clone();
        // This test thread's own folder (`ifu::folder`), not the shared
        // temporary folder, so tests on other threads never touch it.
        let expected = ifu::folder().join(ifu::file_name());
        assert_eq!(opened, [expected.to_string_lossy().into_owned()]);
        assert_eq!(
            std::fs::read(&expected).expect("the IFU is written"),
            ifu::HTML
        );
        std::fs::remove_dir_all(ifu::folder()).expect("the test's IFU folder is removed");
    }

    // Story 1052: Help › About SigilEdit says *Built by Sigil Factory*
    // beside the *Made with Slint* attribution, and following it opens the
    // Sigil Factory site; its *Instructions for Use* opens the IFU.
    #[test]
    fn the_about_box_says_built_by_sigil_factory_and_links_to_its_site() {
        let links = Rc::new(crate::test_support::FakeLinks::default());
        let session = crate::test_support::open_session_with_links(Rc::default(), links.clone());
        let window = session.window();
        assert!(!exists(window, ifu::BUILT_BY));
        choose(window, "Help", "About SigilEdit");
        assert!(exists(window, about::ABOUT_TEXT));
        assert!(about::ABOUT_TEXT.contains("Made with Slint"));
        find(window, ifu::BUILT_BY).invoke_accessible_default_action();
        assert_eq!(*links.opened.borrow(), [ifu::FACTORY_URL]);
        assert_eq!(ifu::FACTORY_URL, "https://www.sigil-suite.com/factory/");
        find(window, ifu::IFU_TITLE).invoke_accessible_default_action();
        let opened = links.opened.borrow().clone();
        assert_eq!(opened.len(), 2);
        let ifu_file = if cfg!(target_arch = "wasm32") {
            ifu::WEB_IFU_FILE.to_owned()
        } else {
            ifu::file_name()
        };
        assert!(opened[1].ends_with(&ifu_file), "{opened:?}");
        #[cfg(not(target_arch = "wasm32"))]
        let _ = std::fs::remove_dir_all(ifu::folder());
    }

    fn press_escape(window: &AppWindow) {
        let escape = SharedString::from(Key::Escape);
        window.window().dispatch_event(WindowEvent::KeyPressed {
            text: escape.clone(),
        });
        window
            .window()
            .dispatch_event(WindowEvent::KeyReleased { text: escape });
    }

    #[test]
    fn help_statement_shows_the_statement_read_only() {
        let window = open_window(1024.0, 700.0);
        assert!(!exists(&window, statement::STATEMENT_TEXT));

        choose(&window, "Help", "Not for Clinical Use Statement");
        assert!(exists(&window, "Not for Clinical Use Statement"));
        assert!(exists(&window, statement::STATEMENT_TEXT));
        for absent in [
            "Quit",
            "Accept and continue",
            "I understand that SigilEdit is not for clinical use.",
        ] {
            assert!(!exists(&window, absent), "{absent}");
        }

        find(&window, "Close").invoke_accessible_default_action();
        assert!(!exists(&window, statement::STATEMENT_TEXT));
    }

    #[test]
    fn escape_closes_the_statement() {
        let window = open_window(1024.0, 700.0);
        choose(&window, "Help", "Not for Clinical Use Statement");
        assert!(exists(&window, statement::STATEMENT_TEXT));

        press_escape(&window);
        assert!(!exists(&window, statement::STATEMENT_TEXT));
    }

    #[test]
    fn saving_the_layout_keeps_the_acceptance() {
        let (store, dir) = temp_store("layout-keeps-acceptance");
        std::fs::write(store.path(), r#"{ "accepted_major": 0 }"#).unwrap();
        let window = open_window_with(&store);
        find(&window, "Collapse patient panel").invoke_accessible_default_action();

        let saved = store.load();
        let _ = std::fs::remove_dir_all(&dir);
        assert!(saved.patient_collapsed);
        assert_eq!(saved.accepted_major, Some(0));
    }

    #[test]
    fn header_controls_overflow_at_the_minimum_window() {
        let window = open_window(1024.0, 700.0);
        assert!(exists(&window, "More view options"));
        assert!(!exists(&window, "Auto-open info"));
    }

    #[test]
    fn header_controls_show_in_a_wide_window() {
        let window = open_window(1440.0, 900.0);
        assert!(!exists(&window, "More view options"));
        assert!(exists(&window, "Auto-open info"));
        assert!(exists(&window, "Varying tags only"));
        assert!(exists(&window, "Names"));
        assert!(exists(&window, "Keywords"));
    }

    // Bug 1035: at the minimum window, 1024 × 700, the inspector folds to
    // its rail, its open preference kept; any wider and it is open at its
    // preferred width.
    #[test]
    fn the_inspector_folds_to_its_rail_at_the_minimum_window() {
        let window = open_window(1024.0, 700.0);
        assert_eq!(find(&window, "Inspector").size().width, layout::RAIL_WIDTH);
        assert!(!window.get_inspector_collapsed(), "the preference is kept");
        assert!(!exists(&window, "Collapse inspector"));

        window.window().set_size(LogicalSize::new(1100.0, 700.0));
        assert_eq!(find(&window, "Inspector").size().width, 340.0);
        assert!(exists(&window, "Collapse inspector"));
        assert!(exists(&window, "Pending changes"));
        window.window().set_size(LogicalSize::new(1024.0, 700.0));
        assert_eq!(find(&window, "Inspector").size().width, layout::RAIL_WIDTH);
    }

    // The folded inspector's rail still opens it, at its preferred width,
    // for as long as the window stays at its minimum width; nothing is
    // saved, and a window widened and narrowed again folds it again.
    #[test]
    fn the_folded_inspector_opens_from_its_rail() {
        let window = open_window(1024.0, 700.0);
        let changes = Rc::new(Cell::new(0));
        window.on_layout_changed({
            let changes = changes.clone();
            move || changes.set(changes.get() + 1)
        });
        let expand = find(&window, "Expand inspector");
        assert_eq!(expand.accessible_enabled(), Some(true));
        expand.invoke_accessible_default_action();
        assert_eq!(find(&window, "Inspector").size().width, 340.0);
        assert_eq!(
            find(&window, "Tag panel").size().width,
            1024.0 - 8.0 - 268.0 - 340.0
        );
        assert!(exists(&window, "Pending changes"));
        assert!(!window.get_inspector_collapsed());
        assert_eq!(changes.get(), 0, "unfolding is not saved");

        // Collapsing it, and opening it again, stays at this width.
        find(&window, "Collapse inspector").invoke_accessible_default_action();
        assert!(window.get_inspector_collapsed());
        assert_eq!(find(&window, "Inspector").size().width, layout::RAIL_WIDTH);
        find(&window, "Expand inspector").invoke_accessible_default_action();
        assert!(!window.get_inspector_collapsed());
        assert_eq!(find(&window, "Inspector").size().width, 340.0);

        // Slint runs `changed` handlers on the next event loop turn.
        window.window().set_size(LogicalSize::new(1100.0, 700.0));
        assert_eq!(find(&window, "Inspector").size().width, 340.0);
        slint::platform::update_timers_and_animations();
        window.window().set_size(LogicalSize::new(1024.0, 700.0));
        slint::platform::update_timers_and_animations();
        assert_eq!(find(&window, "Inspector").size().width, layout::RAIL_WIDTH);
    }

    #[test]
    fn panels_are_drawn_at_the_fitted_widths() {
        let window = open_window(1440.0, 900.0);
        assert_eq!(find(&window, "Patient panel").size().width, 268.0);
        assert_eq!(find(&window, "Inspector").size().width, 340.0);
        assert_eq!(
            find(&window, "Tag panel").size().width,
            1440.0 - 8.0 - 608.0
        );
    }

    /// The top and bottom edge of the element labelled `label`.
    fn vertical_span(window: &AppWindow, label: &str) -> (f32, f32) {
        let element = find(window, label);
        let top = element.absolute_position().y;
        (top, top + element.size().height)
    }

    #[test]
    fn body_fills_the_window_below_the_menu_bar() {
        // The testing backend draws the menu bar in the window, as on
        // Windows. The panel row once kept the side panels' heading height
        // whatever the window's height (#688).
        let mut tag_top = None;
        let mut tag_heights = Vec::new();
        for (width, height) in [(1024.0, 700.0), (1024.0, 900.0), (1440.0, 1200.0)] {
            let window = open_window(width, height);
            let size = format!("{width} × {height}");

            let (_, menu_bottom) = vertical_span(&window, "File");
            let (status_top, status_bottom) = vertical_span(&window, "Status bar");
            assert_eq!(status_bottom, height, "{size}: status bar bottom");
            assert_eq!(
                status_bottom - status_top,
                24.0,
                "{size}: status bar height"
            );

            let (top, bottom) = vertical_span(&window, "Tag panel");
            assert!(
                menu_bottom <= top,
                "{size}: the menu bar is above the panels"
            );
            for label in ["Patient panel", "Inspector"] {
                assert_eq!(
                    vertical_span(&window, label),
                    (top, bottom),
                    "{size}: {label}"
                );
            }
            assert_eq!(
                bottom, status_top,
                "{size}: the panels reach the status bar"
            );
            assert_eq!(*tag_top.get_or_insert(top), top, "{size}: panel row top");
            tag_heights.push(bottom - top);
            assert_eq!(
                bottom - top,
                height - top - 24.0,
                "{size}: panel row height"
            );

            // With no settings the inspector is open, not its rail, and the
            // panel headings stay at the top of the taller panels. At the
            // minimum width it is folded to its rail (bug 1035), its
            // preference kept.
            assert!(!window.get_inspector_collapsed());
            let folded = width <= layout::INSPECTOR_FOLD_WIDTH;
            assert_eq!(
                find(&window, "Inspector").size().width == layout::RAIL_WIDTH,
                folded,
                "{size}: the inspector's rail"
            );
            let labels: &[&str] = if folded {
                &["Collapse patient panel"]
            } else {
                &["Collapse patient panel", "Collapse inspector"]
            };
            for label in labels {
                assert_eq!(
                    vertical_span(&window, label).0,
                    top + 8.0,
                    "{size}: {label}"
                );
            }
        }
        assert_eq!(tag_heights[1] - tag_heights[0], 200.0);
    }

    #[test]
    fn collapsed_panels_fill_the_window_height() {
        // Wide enough for the inspector to open, so it can be collapsed.
        let window = open_window(1100.0, 900.0);
        find(&window, "Collapse patient panel").invoke_accessible_default_action();
        find(&window, "Collapse inspector").invoke_accessible_default_action();
        let (status_top, status_bottom) = vertical_span(&window, "Status bar");
        assert_eq!(status_bottom, 900.0);
        let tag = vertical_span(&window, "Tag panel");
        assert_eq!(tag.1, status_top);
        for label in ["Patient panel", "Inspector"] {
            assert_eq!(vertical_span(&window, label), tag, "{label}");
        }
    }

    #[test]
    fn collapsing_the_patient_panel_reports_the_change() {
        let window = open_window(1440.0, 900.0);
        let changes = Rc::new(Cell::new(0));
        window.on_layout_changed({
            let changes = changes.clone();
            move || changes.set(changes.get() + 1)
        });

        find(&window, "Collapse patient panel").invoke_accessible_default_action();

        assert_eq!(changes.get(), 1);
        assert!(window.get_patient_collapsed());
        assert!(exists(&window, "Expand patient panel"));
        assert!(!exists(&window, "Collapse patient panel"));
        assert_eq!(
            find(&window, "Patient panel").size().width,
            layout::RAIL_WIDTH
        );
    }

    #[test]
    fn saving_the_layout_keeps_unknown_settings() {
        let dir = std::env::temp_dir().join(format!(
            "sigiledit-window-settings-test-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let store = SettingsStore::new(dir.join(settings::FILE_NAME));
        std::fs::write(
            store.path(),
            r#"{ "future_setting": "light", "patient_width": 300.0 }"#,
        )
        .unwrap();

        i_slint_backend_testing::init_no_event_loop();
        let window = build_window(Some(store.clone())).expect("the window opens");
        window.window().set_size(LogicalSize::new(1440.0, 900.0));
        window.show().expect("the window shows");
        find(&window, "Collapse patient panel").invoke_accessible_default_action();

        let saved = store.load();
        let _ = std::fs::remove_dir_all(&dir);
        assert!(saved.patient_collapsed);
        assert_eq!(saved.patient_width, 300.0);
        assert_eq!(saved.unknown["future_setting"], "light");
    }

    /// A settings store in a new, empty folder named after `test`, and the
    /// folder, to remove at the end.
    fn temp_store(test: &str) -> (SettingsStore, std::path::PathBuf) {
        let dir = std::env::temp_dir().join(format!("sigiledit-{test}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        (SettingsStore::new(dir.join(settings::FILE_NAME)), dir)
    }

    /// A headless workspace window on the settings in `store`.
    fn open_window_with(store: &SettingsStore) -> AppWindow {
        if !BACKEND_READY.replace(true) {
            i_slint_backend_testing::init_no_event_loop();
        }
        let window = build_window(Some(store.clone())).expect("the window opens");
        window.window().set_size(LogicalSize::new(1440.0, 900.0));
        window.show().expect("the window shows");
        window
    }

    fn tokens_dark(window: &AppWindow) -> bool {
        window.global::<Tokens>().get_dark()
    }

    /// Which of the View menu's three theme items show a ✓.
    fn theme_ticks(window: &AppWindow) -> [bool; 3] {
        ["Dark Theme", "Light Theme", "Match System Theme"]
            .map(|item| is_ticked(window, "View", item))
    }

    /// Sets the operating system's theme as the platform does, and runs the
    /// `changed` handlers it sets off: the scheme component's, then the
    /// window's.
    fn set_platform_dark(window: &AppWindow, dark: bool) {
        use i_slint_core::items::ColorScheme;
        i_slint_core::window::WindowInner::from_pub(window.window())
            .context()
            .set_color_scheme(if dark {
                ColorScheme::Dark
            } else {
                ColorScheme::Light
            });
        slint::platform::update_timers_and_animations();
        slint::platform::update_timers_and_animations();
    }

    #[test]
    fn view_theme_items_choose_and_tick_the_theme() {
        let window = open_window(1440.0, 900.0);
        assert_eq!(theme_ticks(&window), [false, false, true]);

        choose(&window, "View", "Dark Theme");
        assert_eq!(theme_ticks(&window), [true, false, false]);
        assert!(tokens_dark(&window));
        assert!(window.get_dark_in_effect());

        choose(&window, "View", "Light Theme");
        assert_eq!(theme_ticks(&window), [false, true, false]);
        assert!(!tokens_dark(&window));
        assert!(!window.get_dark_in_effect());

        choose(&window, "View", "Match System Theme");
        assert_eq!(theme_ticks(&window), [false, false, true]);
    }

    #[test]
    fn choosing_the_ticked_theme_keeps_its_tick() {
        let window = open_window(1440.0, 900.0);
        choose(&window, "View", "Match System Theme");
        assert_eq!(theme_ticks(&window), [false, false, true]);

        choose(&window, "View", "Dark Theme");
        choose(&window, "View", "Dark Theme");
        assert_eq!(theme_ticks(&window), [true, false, false]);
        assert!(tokens_dark(&window));
    }

    #[test]
    fn theme_switch_is_named_dark_theme_and_shows_the_theme() {
        let window = open_window(1440.0, 900.0);
        let switch = find(&window, "Dark theme");
        assert_eq!(switch.accessible_checked(), Some(false));

        switch.invoke_accessible_default_action();
        assert_eq!(switch.accessible_checked(), Some(true));
        assert!(tokens_dark(&window));
        assert_eq!(theme_ticks(&window), [true, false, false]);

        find(&window, "Dark theme").mock_single_click(PointerEventButton::Left);
        assert_eq!(
            find(&window, "Dark theme").accessible_checked(),
            Some(false)
        );
        assert_eq!(theme_ticks(&window), [false, true, false]);
    }

    #[test]
    fn theme_switch_shows_in_both_window_sizes() {
        for (width, height) in [(1024.0, 700.0), (1440.0, 900.0)] {
            let window = open_window(width, height);
            let switch = find(&window, "Dark theme");
            let right = switch.absolute_position().x + switch.size().width;
            assert!(right <= width, "{width} × {height}");
            assert_eq!(switch.size().width, 24.0);
        }
    }

    #[test]
    fn the_top_row_has_the_search_tags_field_before_the_theme_switch() {
        for (width, height) in [(1024.0, 700.0), (1440.0, 900.0)] {
            let window = open_window(width, height);
            let field = ElementHandle::find_by_element_type_name(&window, "SearchField")
                .next()
                .expect("the search field");
            assert_eq!(field.size().width, 240.0);
            let input = find(&window, "Search tags");
            assert_eq!(input.accessible_role(), Some(AccessibleRole::TextInput));
            assert_eq!(input.accessible_value().as_deref(), Some(""));
            assert!(exists(&window, "Search tag, keyword or value  Ctrl+F"));
            let switch = find(&window, "Dark theme");
            let right = field.absolute_position().x + field.size().width;
            assert!(right <= switch.absolute_position().x, "{width} × {height}");
            // In the same row as the switch, both 24 px high.
            assert_eq!(field.size().height, switch.size().height);
            assert_eq!(field.absolute_position().y, switch.absolute_position().y);
        }
    }

    /// The view tabs, in the order the row shows them, by title.
    fn tabs(window: &AppWindow) -> Vec<ElementHandle> {
        let mut tabs: Vec<ElementHandle> =
            ElementHandle::find_by_element_type_name(window, "ViewTab")
                .filter(|tab| tab.accessible_role() == Some(AccessibleRole::Tab))
                .collect();
        tabs.sort_by(|a, b| a.absolute_position().x.total_cmp(&b.absolute_position().x));
        tabs
    }

    fn tab_titles(window: &AppWindow) -> Vec<String> {
        tabs(window)
            .iter()
            .map(|tab| tab.accessible_label().unwrap_or_default().to_string())
            .collect()
    }

    /// The title of the tab drawn as active.
    fn active_tab(window: &AppWindow) -> Option<String> {
        tabs(window)
            .iter()
            .find(|tab| tab.accessible_item_selected() == Some(true))
            .map(|tab| tab.accessible_label().unwrap_or_default().to_string())
    }

    /// The tab titled `title`.
    fn tab(window: &AppWindow, title: &str) -> ElementHandle {
        tabs(window)
            .into_iter()
            .find(|tab| tab.accessible_label().as_deref() == Some(title))
            .unwrap_or_else(|| panic!("a view tab {title:?}"))
    }

    /// A window whose Graphics, Beam's-eye view and Compliance commands
    /// show their views, as Rust's handlers do once a session is built.
    fn window_with_views(width: f32, height: f32) -> AppWindow {
        let window = open_window(width, height);
        for (view, set) in [
            (
                ui::MainView::Graphics,
                AppWindow::on_open_graphics as fn(&AppWindow, _),
            ),
            (ui::MainView::BeamsEye, AppWindow::on_open_beams_eye),
            (ui::MainView::Compliance, AppWindow::on_open_compliance),
        ] {
            let weak = window.as_weak();
            set(
                &window,
                Box::new(move || {
                    if let Some(window) = weak.upgrade() {
                        window.set_main_view(view);
                    }
                }) as Box<dyn Fn()>,
            );
        }
        window
    }

    const FIVE_TABS: [&str; 5] = [
        "Tag tree",
        "Graphics",
        "Beam's-eye view",
        "Compliance",
        "Reference graph",
    ];

    // Bugs 1035 and 1058: every view shows the one tab row, with the five
    // tabs of the table in its order, the reference graph fifth, the view's
    // own active; a click on each tab reaches its view, and no tab has a ×.
    #[test]
    fn every_view_shows_the_same_five_tabs() {
        let window = window_with_views(1440.0, 900.0);
        let table: Vec<&str> = menus::VIEW_TABS.iter().map(|tab| tab.title).collect();
        assert_eq!(table, FIVE_TABS);
        for (view, graph, active) in [
            (ui::MainView::Tags, false, "Tag tree"),
            (ui::MainView::Graphics, false, "Graphics"),
            (ui::MainView::BeamsEye, false, "Beam's-eye view"),
            (ui::MainView::Compliance, false, "Compliance"),
            (ui::MainView::Tags, true, "Reference graph"),
        ] {
            let show = |window: &AppWindow| {
                window.set_main_view(view);
                window.set_graph_active(graph);
            };
            show(&window);
            assert_eq!(tab_titles(&window), FIVE_TABS, "{active}");
            assert_eq!(active_tab(&window).as_deref(), Some(active), "{active}");
            for (title, to, to_graph) in [
                ("Graphics", ui::MainView::Graphics, graph),
                ("Beam's-eye view", ui::MainView::BeamsEye, graph),
                ("Compliance", ui::MainView::Compliance, graph),
                ("Reference graph", ui::MainView::Tags, true),
                ("Tag tree", ui::MainView::Tags, false),
            ] {
                show(&window);
                tab(&window, title).mock_single_click(PointerEventButton::Left);
                assert_eq!(window.get_main_view(), to, "{title} from {active}");
                if to == ui::MainView::Tags {
                    assert_eq!(window.get_graph_active(), to_graph, "{title} from {active}");
                }
                assert_eq!(active_tab(&window).as_deref(), Some(title), "{active}");
            }
        }
        assert!(
            !source_has("view-tab-row.slint", "closable")
                && !source_has("reference-graph.slint", "close-label"),
            "no tab can be closed"
        );
    }

    /// Whether `ui/<name>` holds `text`.
    fn source_has(name: &str, text: &str) -> bool {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("ui")
            .join(name);
        std::fs::read_to_string(path)
            .expect("the Slint source")
            .contains(text)
    }

    // Bug 1058: nothing remembers the reference graph open any more. A
    // settings file that says it is, as an older or newer build might
    // write, opens without an error, on the tag tree with all five tabs.
    #[test]
    fn a_setting_that_remembers_the_graph_open_is_ignored() {
        let (store, dir) = temp_store("graph-open-setting");
        std::fs::write(
            store.path(),
            r#"{ "patient_width": 300.0, "graph_open": true, "reference_graph": { "open": true } }"#,
        )
        .unwrap();
        let window = open_window_with(&store);
        assert_eq!(window.get_main_view(), ui::MainView::Tags);
        assert!(!window.get_graph_active());
        assert_eq!(tab_titles(&window), FIVE_TABS);
        assert_eq!(active_tab(&window).as_deref(), Some("Tag tree"));
        assert_eq!(store.load().patient_width, 300.0);
        let _ = std::fs::remove_dir_all(&dir);
    }

    // Bug 1035: the tabs, the search field and the theme switch share one
    // row, right under the menu bar, and the panels start right under it.
    #[test]
    fn the_tabs_search_and_switch_share_one_row_under_the_menu_bar() {
        for (width, height) in [(1024.0, 700.0), (1440.0, 900.0)] {
            let window = open_window(width, height);
            let size = format!("{width} × {height}");
            // The window's body starts under the menu bar, drawn in the
            // window as on Windows, and the row is the first thing in it.
            let (_, menu_bottom) = vertical_span(&window, "File");
            let row = ElementHandle::find_by_element_type_name(&window, "ViewTabRow")
                .next()
                .expect("the view tab row");
            let row_top = row.absolute_position().y;
            assert!(
                menu_bottom <= row_top && row_top - menu_bottom < 16.0,
                "{size}"
            );
            assert_eq!(row.size().height, layout::TAB_ROW_HEIGHT, "{size}");
            assert_eq!(
                ElementHandle::find_by_element_type_name(&window, "ViewTabRow").count(),
                1,
                "{size}: one row"
            );
            let centre = |element: &ElementHandle| {
                element.absolute_position().y + element.size().height / 2.0
            };
            let row_centre = row_top + layout::TAB_ROW_HEIGHT / 2.0;
            for element in tabs(&window)
                .into_iter()
                .chain([find(&window, "Search tags"), find(&window, "Dark theme")])
            {
                assert_eq!(
                    centre(&element),
                    row_centre,
                    "{size}: {:?}",
                    element.accessible_label()
                );
            }
            let (top, _) = vertical_span(&window, "Tag panel");
            assert_eq!(
                top,
                row_top + layout::TAB_ROW_HEIGHT,
                "{size}: no second strip"
            );
        }
    }

    // Bug 1035: the tabs keep their whole width and never overlap the
    // search field; in a row too narrow for both, the field gives way
    // first, down to its magnifier.
    #[test]
    fn a_narrow_row_shrinks_the_search_field_before_the_tabs() {
        let field = |window: &AppWindow| {
            ElementHandle::find_by_element_type_name(window, "SearchField")
                .next()
                .expect("the search field")
        };
        let widths = |window: &AppWindow| -> Vec<f32> {
            tabs(window).iter().map(|tab| tab.size().width).collect()
        };
        let window = open_window(1024.0, 700.0);
        let full = widths(&window);
        assert_eq!(full.len(), 5);
        assert_eq!(
            field(&window).size().width,
            240.0,
            "room for the whole field"
        );
        // Narrower than the minimum window, as only a test can make it.
        for width in [700.0, 600.0] {
            window.window().set_size(LogicalSize::new(width, 700.0));
            assert_eq!(widths(&window), full, "{width}: the tabs keep their width");
            let last = tabs(&window).pop().unwrap();
            let field = field(&window);
            assert!(field.size().width < 240.0, "{width}: the field gives way");
            assert!(field.size().width >= 24.0, "{width}: its magnifier stays");
            assert!(
                last.absolute_position().x + last.size().width <= field.absolute_position().x,
                "{width}: the tabs end before the field"
            );
        }
    }

    // Bugs 1035 and 1058: Ctrl+1 to Ctrl+5 are the five tabs in the row's
    // order, the table's, whatever was shown before and whether or not the
    // reference graph has been shown; Ctrl+1 goes back to the tag tree from
    // any view. While a text field has the focus they type nothing and
    // switch nothing.
    #[test]
    fn ctrl_and_a_number_are_always_the_same_tab() {
        let window = window_with_views(1440.0, 900.0);
        window.set_beams_eye_available(true);
        let shown_graph = Rc::new(Cell::new(0));
        window.on_show_reference_graph({
            let shown_graph = shown_graph.clone();
            move || shown_graph.set(shown_graph.get() + 1)
        });
        window.set_has_files(true);
        let shown = |window: &AppWindow| active_tab(window).unwrap_or_default();
        let table: Vec<(char, &str)> = menus::VIEW_TABS
            .iter()
            .map(|tab| (tab.shortcut.chars().last().unwrap(), tab.title))
            .collect();
        assert_eq!(
            table,
            [
                ('1', "Tag tree"),
                ('2', "Graphics"),
                ('3', "Beam's-eye view"),
                ('4', "Compliance"),
                ('5', "Reference graph"),
            ]
        );
        // Before the graph is shown, then after, and from every tab.
        for round in 0..2 {
            for &(key, title) in &table {
                for &(from, _) in &table {
                    press_ctrl(&window, from);
                    press_ctrl(&window, key);
                    assert_eq!(
                        shown(&window),
                        title,
                        "Ctrl+{key} after Ctrl+{from}, round {round}"
                    );
                }
            }
        }
        assert!(shown_graph.get() > 0, "Ctrl+5 builds the graph");
        assert_eq!(tab_titles(&window), FIVE_TABS);
        press_ctrl(&window, '1');
        assert_eq!(shown(&window), "Tag tree");

        // The View menu shows each tab's item with the table's shortcut,
        // and the Reference Graph item is no check item.
        let rows: Vec<(String, String)> = open_menu(&window, "View")
            .into_iter()
            .filter_map(|(row, _)| match row {
                Row::Item {
                    title, shortcut, ..
                } => Some((title, shortcut)),
                Row::Separator => None,
            })
            .collect();
        close_menu(&window, "View");
        let tabs: Vec<(String, String)> = menus::VIEW_TABS
            .iter()
            .map(|tab| {
                (
                    tab.menu_title.to_owned(),
                    menus::keys(tab.shortcut).unwrap().to_string(),
                )
            })
            .collect();
        assert_eq!(rows[..5], tabs[..], "{rows:?}");

        // Typing in the search field, Ctrl+3 stays there.
        press_ctrl(&window, 'f');
        press_ctrl(&window, '3');
        assert_eq!(shown(&window), "Tag tree");
        assert_eq!(window.get_main_view(), ui::MainView::Tags);
    }

    // Bug 1035: leaving the tag tree with the focus in the search field
    // takes the focus out of it as it is disabled, so Ctrl+1 still goes
    // back to the tag tree and Ctrl+F finds the field again there.
    #[test]
    fn leaving_the_tag_tree_from_the_search_field_keeps_the_view_shortcuts() {
        let window = window_with_views(1440.0, 900.0);
        window.set_beams_eye_available(true);
        window.set_has_files(true);
        for title in ["Graphics", "Beam's-eye view", "Compliance"] {
            press_ctrl(&window, 'f');
            // With the focus in the field, Ctrl+2 is the field's own.
            press_ctrl(&window, '2');
            assert_eq!(active_tab(&window).as_deref(), Some("Tag tree"));
            tab(&window, title).mock_single_click(PointerEventButton::Left);
            assert_eq!(active_tab(&window).as_deref(), Some(title));
            press_ctrl(&window, '1');
            assert_eq!(window.get_main_view(), ui::MainView::Tags, "{title}");
            assert_eq!(active_tab(&window).as_deref(), Some("Tag tree"));
        }
        // Ctrl+F still finds the field once back in the tag tree.
        press_ctrl(&window, 'f');
        let text = SharedString::from("x");
        window
            .window()
            .dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
        window
            .window()
            .dispatch_event(WindowEvent::KeyReleased { text });
        assert_eq!(
            find(&window, "Search tags").accessible_value().as_deref(),
            Some("x")
        );
    }

    // Bugs 1035 and 1058: View › Tag Tree goes back to the tag tree, from
    // the reference graph too; View › Reference Graph goes to the graph's
    // tab, which stays there either way.
    #[test]
    fn view_tag_tree_and_view_reference_graph_go_to_their_tabs() {
        let window = open_window(1440.0, 900.0);
        window.set_has_files(true);
        window.set_main_view(ui::MainView::Compliance);
        choose(&window, "View", "Tag Tree");
        assert_eq!(window.get_main_view(), ui::MainView::Tags);
        window.set_main_view(ui::MainView::Compliance);
        choose(&window, "View", "Reference Graph");
        assert_eq!(window.get_main_view(), ui::MainView::Tags);
        assert!(window.get_graph_active());
        assert_eq!(active_tab(&window).as_deref(), Some("Reference graph"));
        // The session behind the window has no file open, and says so as
        // it builds the graph: the test says one is open again.
        window.set_has_files(true);
        // Chosen again, it stays on the graph: it is no check item that
        // opens and closes it.
        assert!(!is_ticked(&window, "View", "Reference Graph"), "no ✓");
        choose(&window, "View", "Reference Graph");
        assert!(window.get_graph_active());
        window.set_has_files(true);
        assert!(!is_ticked(&window, "View", "Reference Graph"), "no ✓");
        choose(&window, "View", "Tag Tree");
        assert!(!window.get_graph_active());
        assert_eq!(tab_titles(&window), FIVE_TABS, "the graph's tab stays");
    }

    // Bug 1035: outside the tag tree the search field stays in its place,
    // disabled, and Ctrl+F does not focus it.
    #[test]
    fn the_search_field_is_disabled_where_there_is_no_tag_table() {
        let window = open_window(1440.0, 900.0);
        assert_eq!(
            find(&window, "Search tags").accessible_enabled(),
            Some(true)
        );
        window.set_main_view(ui::MainView::Compliance);
        let input = find(&window, "Search tags");
        assert_eq!(input.accessible_enabled(), Some(false));
        press_ctrl(&window, 'f');
        let text = SharedString::from("x");
        window
            .window()
            .dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
        window
            .window()
            .dispatch_event(WindowEvent::KeyReleased { text });
        assert_eq!(input.accessible_value().as_deref(), Some(""));
    }

    #[test]
    fn ctrl_f_focuses_the_search_field() {
        let window = open_window(1024.0, 700.0);
        let typed = Rc::new(RefCell::new(Vec::new()));
        window.on_tag_filter_edited({
            let typed = typed.clone();
            move |text| typed.borrow_mut().push(text.to_string())
        });
        press_ctrl(&window, 'f');
        for key in ["x", "y"] {
            let text = SharedString::from(key);
            window
                .window()
                .dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
            window
                .window()
                .dispatch_event(WindowEvent::KeyReleased { text });
        }
        assert_eq!(
            find(&window, "Search tags").accessible_value().as_deref(),
            Some("xy")
        );
        assert_eq!(*typed.borrow(), ["x", "xy"]);
        assert!(!exists(&window, "Search tag, keyword or value  Ctrl+F"));
    }

    #[test]
    fn match_system_follows_system_dark() {
        let window = open_window(1440.0, 900.0);
        window.set_system_dark(true);
        slint::platform::update_timers_and_animations();
        assert!(tokens_dark(&window));
        assert_eq!(find(&window, "Dark theme").accessible_checked(), Some(true));

        window.set_system_dark(false);
        slint::platform::update_timers_and_animations();
        assert!(!tokens_dark(&window));
    }

    #[test]
    fn match_system_follows_the_platform_scheme() {
        let window = open_window(1440.0, 900.0);
        set_platform_dark(&window, false);
        assert!(!tokens_dark(&window));

        set_platform_dark(&window, true);
        assert!(window.get_system_dark());
        assert!(tokens_dark(&window));

        set_platform_dark(&window, false);
        assert!(!tokens_dark(&window));
    }

    #[test]
    fn forcing_the_window_palette_does_not_hide_the_system_scheme() {
        let window = open_window(1440.0, 900.0);
        set_platform_dark(&window, false);
        // The window's own palette is now forced dark.
        choose(&window, "View", "Dark Theme");
        slint::platform::update_timers_and_animations();
        assert!(!window.get_system_dark());

        choose(&window, "View", "Match System Theme");
        set_platform_dark(&window, true);
        assert!(tokens_dark(&window));
    }

    #[test]
    fn the_switch_ends_match_system() {
        let window = open_window(1440.0, 900.0);
        window.set_system_dark(true);
        slint::platform::update_timers_and_animations();
        assert!(tokens_dark(&window));

        find(&window, "Dark theme").invoke_accessible_default_action();
        assert!(!tokens_dark(&window));
        assert_eq!(theme_ticks(&window), [false, true, false]);

        window.set_system_dark(false);
        slint::platform::update_timers_and_animations();
        window.set_system_dark(true);
        slint::platform::update_timers_and_animations();
        assert!(!tokens_dark(&window));
    }

    #[test]
    fn theme_choice_is_remembered() {
        let (store, dir) = temp_store("theme-remembered");
        let window = open_window_with(&store);
        choose(&window, "View", "Light Theme");
        drop(window);

        let window = open_window_with(&store);
        let saved = store.load();
        let ticks = theme_ticks(&window);
        let dark = tokens_dark(&window);
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(saved.theme, ThemeChoice::Light);
        assert_eq!(ticks, [false, true, false]);
        assert!(!dark);
    }

    #[test]
    fn an_unknown_remembered_theme_is_match_system() {
        let (store, dir) = temp_store("theme-unknown");
        std::fs::write(store.path(), r#"{ "theme": "purple" }"#).unwrap();
        let window = open_window_with(&store);
        let ticks = theme_ticks(&window);
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(ticks, [false, false, true]);
    }

    #[test]
    fn saving_the_layout_keeps_the_theme() {
        let (store, dir) = temp_store("layout-keeps-theme");
        std::fs::write(store.path(), r#"{ "theme": "dark" }"#).unwrap();
        let window = open_window_with(&store);
        assert!(tokens_dark(&window));
        find(&window, "Collapse patient panel").invoke_accessible_default_action();

        let saved = store.load();
        let _ = std::fs::remove_dir_all(&dir);
        assert!(saved.patient_collapsed);
        assert_eq!(saved.theme, ThemeChoice::Dark);
    }

    #[test]
    fn choosing_a_theme_keeps_the_layout() {
        let (store, dir) = temp_store("theme-keeps-layout");
        std::fs::write(store.path(), r#"{ "patient_collapsed": true }"#).unwrap();
        let window = open_window_with(&store);
        choose(&window, "View", "Dark Theme");

        let saved = store.load();
        let _ = std::fs::remove_dir_all(&dir);
        assert!(saved.patient_collapsed);
        assert_eq!(saved.theme, ThemeChoice::Dark);
    }

    #[test]
    fn reset_panel_layout_keeps_the_theme() {
        let (store, dir) = temp_store("reset-keeps-theme");
        let window = open_window_with(&store);
        choose(&window, "View", "Dark Theme");
        choose(&window, "Window", "Reset Panel Layout");

        let saved = store.load();
        let ticks = theme_ticks(&window);
        let dark = tokens_dark(&window);
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(saved.theme, ThemeChoice::Dark);
        assert_eq!(ticks, [true, false, false]);
        assert!(dark);
    }

    #[test]
    fn current_settings_reads_the_window() {
        let window = open_window(1440.0, 900.0);
        window.set_inspector_width(400.0);
        window.set_inspector_collapsed(true);
        window.set_tag_columns(ui::ColumnWidths {
            name: 250.0,
            vr: 50.0,
            vm: 40.0,
            length: 80.0,
        });
        assert_eq!(
            current_settings(&window),
            UiSettings {
                inspector_width: 400.0,
                inspector_collapsed: true,
                name_column_width: 250.0,
                vr_column_width: 50.0,
                vm_column_width: 40.0,
                length_column_width: 80.0,
                ..UiSettings::default()
            }
        );
    }

    // SE-81: the tag table's column widths are saved with the side panels'
    // when a drag ends, and come back when the app opens again.
    #[test]
    fn column_widths_come_back_after_a_restart() {
        let (store, dir) = temp_store("columns-restart");
        let window = open_window_with(&store);
        let border = find(&window, "Resize the Tag · Name column");
        let (at, size) = (border.absolute_position(), border.size());
        let center = slint::LogicalPosition::new(at.x + size.width / 2.0, at.y + size.height / 2.0);
        border.mock_drag(
            slint::LogicalPosition::new(center.x + 40.0, center.y),
            PointerEventButton::Left,
        );
        let vr_x = find(&window, "VR").absolute_position().x;
        let saved = store.load();
        drop(window);

        let window = open_window_with(&store);
        slint::platform::update_timers_and_animations();
        let columns = window.get_tag_columns();
        let vr_x_again = find(&window, "VR").absolute_position().x;
        let _ = std::fs::remove_dir_all(&dir);
        let wider = columns::DEFAULT_NAME_WIDTH + 40.0;
        assert_eq!(saved.name_column_width, wider);
        assert_eq!(saved.vr_column_width, columns::DEFAULT_VR_WIDTH);
        assert_eq!(columns.name, wider);
        assert_eq!(vr_x_again, vr_x);
        // VR starts after the patient panel, a splitter, the 22 px start
        // and the wider *Tag · Name*, and its gap.
        assert_eq!(vr_x, 268.0 + 4.0 + 22.0 + wider + 8.0);
    }

    // Opening files (SE-19).

    use sigiledit_model::Location;
    use std::path::Path;

    const SMALL_COUNT: usize = 10;

    fn press_ctrl_shift(window: &AppWindow, key: char) {
        let modifiers = [Key::Control, Key::Shift].map(SharedString::from);
        let key = SharedString::from(key.to_string());
        for modifier in &modifiers {
            window.window().dispatch_event(WindowEvent::KeyPressed {
                text: modifier.clone(),
            });
        }
        window
            .window()
            .dispatch_event(WindowEvent::KeyPressed { text: key.clone() });
        window
            .window()
            .dispatch_event(WindowEvent::KeyReleased { text: key });
        for modifier in modifiers.into_iter().rev() {
            window
                .window()
                .dispatch_event(WindowEvent::KeyReleased { text: modifier });
        }
    }

    fn open_count(session: &Session) -> usize {
        session.workspace().files().len()
    }

    fn clipboard(window: &AppWindow) -> Option<String> {
        i_slint_core::window::WindowInner::from_pub(window.window())
            .context()
            .platform()
            .clipboard_text(i_slint_core::platform::Clipboard::DefaultClipboard)
    }

    #[test]
    fn ctrl_o_opens_the_files_picked() {
        let dir = SessionDir::new("ctrl-o");
        let picker = Rc::new(FakePicker {
            files: vec![
                dir.path("patient/ct/ct-001.dcm"),
                dir.path("patient/ct/ct-002.dcm"),
            ],
            ..FakePicker::default()
        });
        let session = open_session(picker.clone());
        press_ctrl(session.window(), 'o');
        assert_eq!(picker.calls.get(), 1);
        assert_eq!(open_count(&session), 2);
        assert_eq!(
            session.window().get_status_left(),
            "1 patient · 1 study · 1 series · 2 instances"
        );
        assert!(!exists(session.window(), "Files skipped"));
    }

    #[test]
    fn ctrl_shift_o_opens_the_folder_picked() {
        let dir = SessionDir::new("ctrl-shift-o");
        let picker = Rc::new(FakePicker {
            folder: vec![dir.path("patient")],
            ..FakePicker::default()
        });
        let session = open_session(picker.clone());
        press_ctrl_shift(session.window(), 'o');
        assert_eq!(picker.calls.get(), 1);
        // The DICOMDIR in the folder is not an instance.
        assert_eq!(open_count(&session), SMALL_COUNT);
    }

    #[test]
    fn file_open_dicomdir_opens_the_files_it_references() {
        let dir = SessionDir::new("menu-dicomdir");
        let picker = Rc::new(FakePicker {
            dicomdir: vec![dir.path("patient/DICOMDIR")],
            ..FakePicker::default()
        });
        let session = open_session(picker);
        choose(session.window(), "File", "Open DICOMDIR…");
        assert_eq!(open_count(&session), SMALL_COUNT);
        assert!(session.workspace().files().iter().all(
            |f| matches!(&f.location, Location::Disk(path) if path.starts_with(dir.path("patient")))
        ));
    }

    #[test]
    fn the_file_menu_commands_ask_the_picker() {
        let picker = Rc::new(FakePicker::default());
        let session = open_session(picker.clone());
        for item in ["Open File…", "Open Folder…", "Open DICOMDIR…"] {
            choose(session.window(), "File", item);
        }
        assert_eq!(picker.calls.get(), 3);
        // Cancelling every dialog opens nothing and changes nothing.
        assert_eq!(open_count(&session), 0);
        assert_eq!(session.window().get_status_left(), "");
    }

    #[test]
    fn opening_again_adds_and_a_folder_already_open_loads_nothing() {
        let dir = SessionDir::new("again");
        let session = open_session(Rc::default());
        session.open_paths(vec![dir.path("patient/ct")]);
        assert_eq!(open_count(&session), 3);
        session.open_paths(vec![dir.path("patient")]);
        assert_eq!(open_count(&session), SMALL_COUNT);

        session.open_paths(vec![dir.path("patient")]);
        assert_eq!(open_count(&session), SMALL_COUNT);
        assert!(!exists(session.window(), "Files skipped"));
        assert_eq!(
            session.window().get_status_left(),
            format!(
                "1 patient · 1 study · 6 series · 10 instances · no new files in {}",
                dir.shown("patient")
            )
        );

        // An empty list does nothing.
        session.open_paths(Vec::new());
        assert_eq!(open_count(&session), SMALL_COUNT);
    }

    /// Adds files that do not open to the session folder.
    fn add_skipped_files(dir: &SessionDir) {
        std::fs::write(dir.path("patient/notes.txt"), "Not DICOM.\n").unwrap();
        let good = std::fs::read(dir.path("patient/ct/ct-001.dcm")).unwrap();
        std::fs::write(dir.path("patient/ct/CT_0045.dcm"), &good[..good.len() - 64]).unwrap();
    }

    #[test]
    fn the_files_skipped_dialog_lists_what_did_not_open() {
        let dir = SessionDir::new("skipped-dialog");
        add_skipped_files(&dir);
        let session = open_session(Rc::default());
        session.open_paths(vec![dir.path("patient")]);
        let window = session.window();
        assert_eq!(open_count(&session), SMALL_COUNT);
        assert!(exists(window, "Files skipped"));
        assert!(exists(window, "2 files skipped"));
        assert!(exists(
            window,
            &format!(
                "Opened 10 of 12 files from {}. Only DICOM Part 10 files are opened.",
                dir.shown("patient")
            )
        ));
        assert!(exists(window, "Skipped files"));
        // The list's rows, each labelled with its file and reason. Only the
        // dialog's list: the patient tree's rows are list items too.
        let mut rows: Vec<String> = Vec::new();
        find(window, "Skipped files").visit_descendants(|e| {
            if e.accessible_role() == Some(i_slint_core::items::AccessibleRole::ListItem) {
                rows.extend(e.accessible_label().map(|label| label.to_string()));
            }
            ControlFlow::<()>::Continue(())
        });
        assert_eq!(
            rows,
            [
                format!(
                    "{}: File ends before its data does",
                    Path::new("ct").join("CT_0045.dcm").display()
                ),
                "notes.txt: Not a DICOM Part 10 file".to_owned(),
            ]
        );
        assert_eq!(
            window.get_status_left(),
            "1 patient · 1 study · 6 series · 10 instances · 2 skipped"
        );

        find(window, "OK").invoke_accessible_default_action();
        assert!(!exists(window, "Files skipped"));
    }

    #[test]
    fn escape_closes_the_files_skipped_dialog() {
        let dir = SessionDir::new("skipped-escape");
        add_skipped_files(&dir);
        let session = open_session(Rc::default());
        session.open_paths(vec![dir.path("patient/notes.txt")]);
        assert!(exists(session.window(), "1 file skipped"));
        press_escape(session.window());
        assert!(!exists(session.window(), "Files skipped"));
    }

    #[test]
    fn copy_list_puts_the_list_on_the_clipboard() {
        let dir = SessionDir::new("skipped-copy");
        add_skipped_files(&dir);
        let session = open_session(Rc::default());
        session.open_paths(vec![dir.path("patient")]);
        find(session.window(), "Copy list").invoke_accessible_default_action();
        let expected = format!(
            "{}\tFile ends before its data does\n{}\tNot a DICOM Part 10 file\n",
            dir.shown("patient/ct/CT_0045.dcm"),
            dir.shown("patient/notes.txt")
        );
        assert_eq!(clipboard(session.window()), Some(expected));
        // Copying leaves the dialog open.
        assert!(exists(session.window(), "Files skipped"));
    }

    #[test]
    fn the_files_skipped_dialog_fits_the_minimum_window_in_both_themes() {
        let dir = SessionDir::new("skipped-fits");
        add_skipped_files(&dir);
        for theme in ["Dark Theme", "Light Theme"] {
            let session = open_session(Rc::default());
            choose(session.window(), "View", theme);
            session.open_paths(vec![dir.path("patient")]);
            let window = session.window();
            for label in ["Files skipped", "2 files skipped", "Copy list", "OK"] {
                let element = find(window, label);
                let (at, size) = (element.absolute_position(), element.size());
                assert!(size.width > 0.0 && size.height > 0.0, "{theme}: {label}");
                assert!(at.x >= 0.0 && at.y >= 0.0, "{theme}: {label} at {at:?}");
                assert!(at.x + size.width <= 1024.0, "{theme}: {label}");
                assert!(at.y + size.height <= 700.0, "{theme}: {label}");
            }
        }
    }

    #[test]
    fn opening_a_missing_path_lists_it() {
        let session = open_session(Rc::default());
        let missing = Path::new("/nonexistent-sigiledit-path/x.dcm").to_path_buf();
        session.open_paths(vec![missing]);
        assert_eq!(open_count(&session), 0);
        assert!(exists(session.window(), "1 file skipped"));
        assert!(exists(session.window(), "x.dcm: Could not read file"));
    }

    /// The icon the window gives the operating system for its title bar and
    /// taskbar button.
    fn window_icon(window: &slint::Window) -> slint::Image {
        use i_slint_core::items::WindowItem;
        let item = i_slint_core::window::WindowInner::from_pub(window)
            .window_item()
            .expect("a window item");
        WindowItem::FIELD_OFFSETS
            .icon()
            .apply_pin(item.as_pin_ref())
            .get()
    }

    #[test]
    fn the_app_icon_is_the_generated_256_px_image() {
        let window = open_window(1024.0, 700.0);
        let icon = window.global::<ui::AppIcon>().get_image();
        assert_eq!((icon.size().width, icon.size().height), (256, 256));
    }

    #[test]
    fn both_windows_set_the_app_icon() {
        let window = open_window(1024.0, 700.0);
        let icon = window.global::<ui::AppIcon>().get_image();
        assert_eq!(window_icon(window.window()), icon, "the workspace window");

        let statement = ui::StatementWindow::new().expect("the statement window opens");
        let icon = statement.global::<ui::AppIcon>().get_image();
        assert_eq!((icon.size().width, icon.size().height), (256, 256));
        assert_eq!(
            window_icon(statement.window()),
            icon,
            "the statement window"
        );
    }

    #[test]
    fn the_about_box_shows_the_mark() {
        let window = open_window(1024.0, 700.0);
        choose(&window, "Help", "About SigilEdit");
        let mark = find(&window, "SigilEdit mark");
        let size = mark.size();
        assert_eq!((size.width, size.height), (36.0, 36.0));
        let at = mark.absolute_position();
        assert!(at.x >= 0.0 && at.y >= 0.0 && at.x + 36.0 <= 1024.0 && at.y + 36.0 <= 700.0);
    }
}
