// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The shortcut card (the Feature's View toolbar, context menu and shortcut
//! card, SE-69b): its tabs, Mouse · Keys · Touch, each a row per action of
//! the input layer's list, [`ACTIONS`], so the card and the input layer are
//! never written twice; and whether it is open, on which tab.
//!
//! It opens on the tab of the input just used (keys on Keys, a mouse, pen
//! or trackpad on Mouse, a finger on Touch) when that input differs from
//! the one that opened it last; opened again the same way, or by an input
//! not known, it remembers the tab it last showed. `?` again, → and ←
//! cycle the tabs.

use super::input::{ACTIONS, ACTIONS_3D, ActionKind};

/// One of the card's tabs.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Tab {
    /// With a mouse or trackpad.
    #[default]
    Mouse,
    /// With keys, or on screen.
    Keys,
    /// With touch.
    Touch,
}

impl Tab {
    /// The tabs, in the card's order.
    pub const ALL: [Tab; 3] = [Tab::Mouse, Tab::Keys, Tab::Touch];

    /// Its name, as its tab shows it.
    pub fn name(self) -> &'static str {
        match self {
            Tab::Mouse => "Mouse",
            Tab::Keys => "Keys",
            Tab::Touch => "Touch",
        }
    }

    /// Its place in [`Tab::ALL`].
    pub fn index(self) -> usize {
        match self {
            Tab::Mouse => 0,
            Tab::Keys => 1,
            Tab::Touch => 2,
        }
    }

    /// The tab at `index` of [`Tab::ALL`], if any.
    pub fn at(index: usize) -> Option<Tab> {
        Tab::ALL.get(index).copied()
    }

    /// The tab `step` tabs on, round from the last to the first.
    pub fn step(self, step: i32) -> Tab {
        let count = Tab::ALL.len() as i32;
        Tab::ALL[(self.index() as i32 + step).rem_euclid(count) as usize]
    }
}

/// The kind of input used last.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InputKind {
    /// A mouse, pen or trackpad.
    Pointer,
    /// The keyboard.
    Keys,
    /// A finger.
    Touch,
}

impl InputKind {
    /// The tab that describes it.
    pub fn tab(self) -> Tab {
        match self {
            InputKind::Pointer => Tab::Mouse,
            InputKind::Keys => Tab::Keys,
            InputKind::Touch => Tab::Touch,
        }
    }
}

/// One row of a tab: an action and how that tab's input gives it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Row {
    /// The action.
    pub kind: ActionKind,
    /// Its name, such as *Pan*.
    pub name: &'static str,
    /// How the tab's input gives it, such as *Left-drag; middle-drag*.
    pub text: &'static str,
}

/// The rows of `tab`: one per action of [`ACTIONS`], in its order.
pub fn rows(tab: Tab) -> Vec<Row> {
    ACTIONS
        .iter()
        .map(|spec| Row {
            kind: spec.kind,
            name: spec.name,
            text: match tab {
                Tab::Mouse => spec.mouse,
                Tab::Keys => spec.keys,
                Tab::Touch => spec.touch,
            },
        })
        .collect()
}

/// One row of a tab of the 3D view's card: an action and how that tab's
/// input gives it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Row3d {
    /// Its name, such as *Orbit*.
    pub name: &'static str,
    /// How the tab's input gives it.
    pub text: &'static str,
}

/// The rows of `tab` for the 3D view: one per action of [`ACTIONS_3D`], in
/// its order.
pub fn rows_3d(tab: Tab) -> Vec<Row3d> {
    ACTIONS_3D
        .iter()
        .map(|spec| Row3d {
            name: spec.name,
            text: match tab {
                Tab::Mouse => spec.mouse,
                Tab::Keys => spec.keys,
                Tab::Touch => spec.touch,
            },
        })
        .collect()
}

/// The card: whether it is open, and its tab, which it keeps while closed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ShortcutCard {
    open: bool,
    tab: Tab,
    /// The input that opened it last, if known.
    opened_by: Option<InputKind>,
}

impl ShortcutCard {
    /// Closed, on Mouse.
    pub fn new() -> Self {
        Self::default()
    }

    /// Whether it is open.
    pub fn is_open(&self) -> bool {
        self.open
    }

    /// The tab it shows, or last showed.
    pub fn tab(&self) -> Tab {
        self.tab
    }

    /// Opens it on the tab of `used`, the input just used, unless the same
    /// input opened it last time or `used` is not known: then on the tab
    /// it last showed.
    pub fn open(&mut self, used: Option<InputKind>) {
        if let Some(used) = used {
            if self.opened_by != Some(used) {
                self.tab = used.tab();
            }
            self.opened_by = Some(used);
        }
        self.open = true;
    }

    /// Shows the tab `step` tabs on: 1 for `?` again or →, −1 for ←.
    pub fn cycle(&mut self, step: i32) {
        self.tab = self.tab.step(step);
    }

    /// Shows `tab`.
    pub fn select(&mut self, tab: Tab) {
        self.tab = tab;
    }

    /// Closes it, keeping its tab for next time.
    pub fn close(&mut self) {
        self.open = false;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_action_has_a_row_on_each_tab_in_the_lists_order() {
        for tab in Tab::ALL {
            let rows = rows(tab);
            assert_eq!(rows.len(), ACTIONS.len(), "{tab:?}");
            for (row, spec) in rows.iter().zip(ACTIONS) {
                assert_eq!(row.kind, spec.kind, "{tab:?}: in the list's order");
                assert_eq!(row.name, spec.name);
                assert!(!row.text.is_empty(), "{tab:?}: {}", row.name);
            }
        }
        assert_eq!(rows(Tab::Mouse)[0].text, "Left-drag; middle-drag");
        assert_eq!(rows(Tab::Keys)[0].text, "Shift + arrows (10% of view)");
        assert_eq!(rows(Tab::Touch)[0].text, "1-finger drag");
    }

    #[test]
    fn no_row_lacks_an_action() {
        for tab in Tab::ALL {
            for row in rows(tab) {
                let specs: Vec<_> = ACTIONS
                    .iter()
                    .filter(|spec| spec.kind == row.kind)
                    .collect();
                assert_eq!(specs.len(), 1, "{tab:?}: {}", row.name);
                let spec = specs[0];
                assert_eq!(row.name, spec.name);
                assert!([spec.mouse, spec.keys, spec.touch].contains(&row.text));
            }
        }
    }

    #[test]
    fn the_tabs_cycle_mouse_keys_touch_and_back() {
        assert_eq!(Tab::ALL.map(Tab::name), ["Mouse", "Keys", "Touch"]);
        let mut card = ShortcutCard::new();
        card.open(None);
        assert_eq!(card.tab(), Tab::Mouse, "Mouse the first time");
        let mut seen = Vec::new();
        for _ in 0..4 {
            card.cycle(1);
            seen.push(card.tab());
        }
        assert_eq!(seen, [Tab::Keys, Tab::Touch, Tab::Mouse, Tab::Keys]);
        card.cycle(-1);
        assert_eq!(card.tab(), Tab::Mouse);
        card.cycle(-1);
        assert_eq!(card.tab(), Tab::Touch, "← from the first goes to the last");
        card.select(Tab::Keys);
        assert_eq!(card.tab(), Tab::Keys);
        assert_eq!(Tab::at(2), Some(Tab::Touch));
        assert_eq!(Tab::at(3), None);
    }

    #[test]
    fn it_opens_on_the_input_just_used_and_else_remembers_its_last_tab() {
        let mut card = ShortcutCard::new();
        assert!(!card.is_open());
        card.open(Some(InputKind::Keys));
        assert!(card.is_open());
        assert_eq!(card.tab(), Tab::Keys);
        card.cycle(1);
        card.close();
        assert!(!card.is_open());
        assert_eq!(card.tab(), Tab::Touch, "kept while closed");
        card.open(None);
        assert_eq!(card.tab(), Tab::Touch, "not known: the last tab");
        card.close();
        card.open(Some(InputKind::Keys));
        assert_eq!(card.tab(), Tab::Touch, "opened by keys again: the last tab");
        card.close();
        card.open(Some(InputKind::Pointer));
        assert_eq!(card.tab(), Tab::Mouse, "a new input: its tab");
        card.cycle(1);
        card.close();
        card.open(Some(InputKind::Pointer));
        assert_eq!(card.tab(), Tab::Keys, "the mouse again: the last tab");
        card.close();
        card.open(Some(InputKind::Touch));
        assert_eq!(card.tab(), Tab::Touch);
    }

    #[test]
    fn the_3d_card_lists_the_3d_actions_on_each_tab() {
        for tab in Tab::ALL {
            let rows = rows_3d(tab);
            assert_eq!(rows.len(), ACTIONS_3D.len());
            assert!(rows.iter().all(|row| !row.text.is_empty()));
        }
        let names: Vec<&str> = rows_3d(Tab::Mouse).iter().map(|r| r.name).collect();
        for name in [
            "Orbit",
            "Roll",
            "Move slab",
            "Standard view",
            "Reset to anterior",
        ] {
            assert!(names.contains(&name), "{name}");
        }
        assert_eq!(
            rows_3d(Tab::Keys)[1].text,
            "Ctrl/⌘ + arrows (1°; Shift: 5°); ⋯ menu"
        );
    }
}
