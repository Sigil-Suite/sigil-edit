// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The inspector's *Pending changes* section (requirements 2.4 and 4.3):
//! the workspace's one list of pending commands
//! ([`sigiledit_model::commands`]), drawn as the Workspace page draws it.
//!
//! - **Totals:** *N edits · M tags*, N the commands and M the changed
//!   elements, each on a line of its own in its card.
//! - **Patient:** *All patients (N)*, N the patients the commands touch,
//!   then one entry per patient touched, by Patient ID, the *(no Patient ID)*
//!   group last. Choosing one lists only the commands that touch it.
//! - **Cards:** one per command, the latest first: the source badge, *YOU*
//!   or *AGENT*, and beside it the agent tool that made it (12.8); where
//!   the edit is; what changed; one line per changed
//!   element, in red when written against a warning; and the patients it
//!   touches, named as the patient tree names them.
//! - **Stale doses** (5.7): above the cards, one line per loaded RTDOSE a
//!   pending plan edit flags as no longer matching its plan, worded as the
//!   save dialog's note ([`sigiledit_save::stale_note`]), in the warn
//!   colours. Worked out from the pending commands at every refresh, so
//!   undo, redo, discard and save update it.
//! - *Review & save…* opens the *Save changes* dialog
//!   ([`crate::save_dialog`]) while edits are pending, in both builds.
//! - With no pending commands it reads *No pending changes*, and *Discard*
//!   and *Review & save…* are disabled.
//!
//! The models are set on the window once and refilled in place.

use std::collections::{BTreeSet, HashMap};
use std::rc::Rc;

use slint::{Model, ModelRc, SharedString, VecModel};

use sigiledit_model::tree::labels::{NO_PATIENT_ID_LABEL, count_text, patient_right};
use sigiledit_model::{Command, PatientKey, PatientTree, Source, Workspace};
use sigiledit_save::stale_note;

use crate::ui::{AppWindow, PendingCard, PendingLine};

/// The totals: *N edits · M tags*.
pub fn totals(commands: &[Command]) -> String {
    let lines: usize = commands
        .iter()
        .map(|command| command.description.lines.len())
        .sum();
    format!(
        "{} · {}",
        count_text(commands.len(), "edit", "edits"),
        count_text(lines, "tag", "tags")
    )
}

/// What the Discard confirmation says, for `count` commands.
pub fn discard_text(count: usize) -> String {
    let verb = if count == 1 { "goes" } else { "go" };
    format!(
        "{} {verb} back to the files as they are on disk. This can't be undone.",
        count_text(count, "edit", "edits")
    )
}

/// What the prompt on closing with pending changes says, for `count`
/// commands.
pub fn close_text(count: usize) -> String {
    let verb = if count == 1 { "is" } else { "are" };
    format!(
        "{} {verb} not saved. Save them, or discard them to close; the files on disk stay as they are.",
        count_text(count, "edit", "edits")
    )
}

/// What the collapsed inspector's badge reads out, for `count` commands.
pub fn badge_label(count: usize) -> String {
    format!("{} pending", count_text(count, "edit", "edits"))
}

/// The name of each patient in `keys`: the patient tree's label, or, for a
/// patient no longer in the tree, its Patient ID and issuer. Where two
/// patients share a name, each is followed by its Patient ID and issuer.
pub fn patient_names(
    keys: &BTreeSet<PatientKey>,
    tree: &PatientTree,
) -> HashMap<PatientKey, String> {
    let name = |key: &PatientKey| match tree.patients.iter().find(|p| &p.key == key) {
        Some(node) => node.label.clone(),
        None => match key {
            PatientKey::Patient { id, issuer } => patient_right(id, issuer),
            PatientKey::NoPatientId => NO_PATIENT_ID_LABEL.to_owned(),
        },
    };
    let names: Vec<(PatientKey, String)> = keys.iter().map(|k| (k.clone(), name(k))).collect();
    names
        .iter()
        .map(|(key, label)| {
            let shared = names.iter().filter(|(_, other)| other == label).count() > 1;
            let label = match key {
                PatientKey::Patient { id, issuer } if shared => {
                    format!("{label} · {}", patient_right(id, issuer))
                }
                _ => label.clone(),
            };
            (key.clone(), label)
        })
        .collect()
}

/// The section's state: which patient the list is filtered to, and the
/// models the window draws.
pub struct PendingState {
    /// The patients of the *Patient* entries after *All patients*.
    options: Vec<PatientKey>,
    /// The patient chosen, or `None` for all.
    filter: Option<PatientKey>,
    patients: Rc<VecModel<SharedString>>,
    cards: Rc<VecModel<PendingCard>>,
    stale: Rc<VecModel<SharedString>>,
    totals: String,
    count: usize,
}

impl Default for PendingState {
    fn default() -> Self {
        PendingState {
            options: Vec::new(),
            filter: None,
            patients: Rc::new(VecModel::from(vec![SharedString::from("All patients (0)")])),
            cards: Rc::new(VecModel::default()),
            stale: Rc::new(VecModel::default()),
            totals: totals(&[]),
            count: 0,
        }
    }
}

impl PendingState {
    /// No pending changes.
    pub fn new() -> Self {
        Self::default()
    }

    /// The *Patient* entries, for the window. The same model for the life
    /// of the state.
    pub fn patients_model(&self) -> ModelRc<SharedString> {
        ModelRc::from(self.patients.clone())
    }

    /// The cards on screen, for the window. The same model for the life of
    /// the state.
    pub fn cards_model(&self) -> ModelRc<PendingCard> {
        ModelRc::from(self.cards.clone())
    }

    /// The stale-dose lines, for the window. The same model for the life
    /// of the state.
    pub fn stale_model(&self) -> ModelRc<SharedString> {
        ModelRc::from(self.stale.clone())
    }

    /// The *Patient* entry chosen: 0 for *All patients*.
    pub fn patient_index(&self) -> usize {
        self.filter
            .as_ref()
            .and_then(|key| self.options.iter().position(|k| k == key))
            .map_or(0, |at| at + 1)
    }

    /// Lists `workspace`'s pending commands again, the patients named as
    /// in `tree`. The patient chosen stays chosen while a command touches
    /// it; otherwise every patient is listed.
    pub fn refresh(&mut self, workspace: &Workspace, tree: &PatientTree) {
        let commands = workspace.pending();
        let touched: BTreeSet<PatientKey> = commands
            .iter()
            .flat_map(|command| command.patients.iter().cloned())
            .collect();
        let names = patient_names(&touched, tree);
        self.options = touched.iter().cloned().collect();
        if self
            .filter
            .as_ref()
            .is_some_and(|key| !touched.contains(key))
        {
            self.filter = None;
        }
        let patients = touched.iter().filter(|key| key.is_patient()).count();
        let mut entries = vec![SharedString::from(format!("All patients ({patients})"))];
        entries.extend(
            self.options
                .iter()
                .map(|key| SharedString::from(&names[key])),
        );
        self.patients.set_vec(entries);

        let cards: Vec<PendingCard> = commands
            .iter()
            .rev()
            .filter(|command| {
                self.filter
                    .as_ref()
                    .is_none_or(|key| command.patients.contains(key))
            })
            .map(|command| card(command, &names))
            .collect();
        self.cards.set_vec(cards);
        let stale: Vec<SharedString> = crate::save_dialog::stale_doses(workspace)
            .iter()
            .map(|dose| SharedString::from(stale_note(&dose.name)))
            .collect();
        if stale.len() != self.stale.row_count()
            || stale
                .iter()
                .enumerate()
                .any(|(index, line)| self.stale.row_data(index).as_ref() != Some(line))
        {
            self.stale.set_vec(stale);
        }
        self.totals = totals(commands);
        self.count = commands.len();
    }

    /// The *Patient* entry at `index` was chosen: 0 lists every command,
    /// another only those that touch its patient.
    pub fn choose(&mut self, index: usize, workspace: &Workspace, tree: &PatientTree) {
        self.filter = index
            .checked_sub(1)
            .and_then(|at| self.options.get(at))
            .cloned();
        self.refresh(workspace, tree);
    }

    /// Gives the totals, the entry chosen and the count to `window`.
    pub fn sync(&self, window: &AppWindow) {
        window.set_pending_totals(self.totals.as_str().into());
        window.set_pending_patient_index(self.patient_index() as i32);
        window.set_pending_count(self.count as i32);
        window.set_pending_badge_label(badge_label(self.count).into());
        window.set_discard_text(discard_text(self.count).into());
        window.set_close_text(close_text(self.count).into());
    }
}

/// `command` as its card shows it, its patients named by `names`.
fn card(command: &Command, names: &HashMap<PatientKey, String>) -> PendingCard {
    let lines: Vec<PendingLine> = command
        .description
        .lines
        .iter()
        .map(|line| PendingLine {
            text: line.text.as_str().into(),
            overridden: line.overridden,
        })
        .collect();
    let patients: Vec<&str> = command
        .patients
        .iter()
        .filter_map(|key| names.get(key).map(String::as_str))
        .collect();
    PendingCard {
        badge: command.source.label().to_uppercase().into(),
        agent: command.source == Source::Agent,
        tool: command.tool.as_deref().unwrap_or_default().into(),
        place: command.description.place.as_str().into(),
        title: command.description.title.as_str().into(),
        lines: ModelRc::new(VecModel::from(lines)),
        patients: patients.join(", ").into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Session;
    use crate::test_support::{SessionDir, exists, find, open_session};
    use crate::ui::ThemeChoice;
    use i_slint_backend_testing::ElementHandle;
    use sigiledit_model::{CommandKind, Edit, ElementPath, FileId};
    use slint::platform::{Key, PointerEventButton, WindowEvent};
    use slint::{ComponentHandle, Model};
    use test_corpus::{PATIENT_ID, PATIENT_NAME};

    /// (0010,0010) Patient's Name.
    const PATIENTS_NAME: u32 = 0x0010_0010;
    /// (0010,0020) Patient ID.
    const PATIENT_ID_TAG: u32 = 0x0010_0020;

    fn opened(test: &str) -> (SessionDir, Session) {
        let dir = SessionDir::new(test);
        let session = open_session(Rc::default());
        session.open_paths(vec![dir.path("patient")]);
        (dir, session)
    }

    /// The open file named `name`.
    fn file(session: &Session, name: &str) -> FileId {
        session
            .workspace()
            .files()
            .iter()
            .find(|f| f.location.file_name() == name)
            .unwrap_or_else(|| panic!("{name} is open"))
            .id
    }

    fn set(session: &Session, name: &str, tag: u32, value: &str, source: Source) {
        let id = file(session, name);
        session
            .apply(
                CommandKind::SetValue,
                vec![Edit::set_value(id, ElementPath::top(tag), value)],
                source,
            )
            .expect("the command applies");
    }

    fn cards(window: &AppWindow) -> Vec<PendingCard> {
        window.get_pending_cards().iter().collect()
    }

    fn lines(card: &PendingCard) -> Vec<String> {
        card.lines
            .iter()
            .map(|line| line.text.to_string())
            .collect()
    }

    fn patients(window: &AppWindow) -> Vec<String> {
        window
            .get_pending_patients()
            .iter()
            .map(|p| p.to_string())
            .collect()
    }

    /// The button labelled `label` of the confirmation card on screen.
    fn card_button(window: &AppWindow, label: &str) -> ElementHandle {
        ElementHandle::find_by_element_type_name(window, "CardButton")
            .find(|button| button.accessible_label().as_deref() == Some(label))
            .unwrap_or_else(|| panic!("a card button {label:?}"))
    }

    /// Presses Control (Cmd on macOS) and `key` together.
    fn press_ctrl(window: &AppWindow, key: char) {
        let control = slint::SharedString::from(Key::Control);
        let key = slint::SharedString::from(key.to_string());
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
        slint::platform::update_timers_and_animations();
    }

    #[test]
    fn totals_and_texts_count_edits_and_tags() {
        assert_eq!(totals(&[]), "0 edits · 0 tags");
        assert_eq!(
            discard_text(1),
            "1 edit goes back to the files as they are on disk. This can't be undone."
        );
        assert_eq!(
            discard_text(3),
            "3 edits go back to the files as they are on disk. This can't be undone."
        );
        assert_eq!(badge_label(1), "1 edit pending");
        assert_eq!(badge_label(2), "2 edits pending");
        assert!(close_text(2).starts_with("2 edits are not saved."));
    }

    #[test]
    fn with_nothing_pending_the_section_says_so() {
        let (_dir, session) = opened("pending-empty");
        let window = session.window();
        assert_eq!(window.get_pending_totals(), "0 edits · 0 tags");
        assert_eq!(patients(window), ["All patients (0)"]);
        assert!(exists(window, "No pending changes"));
        assert_eq!(window.get_pending_count(), 0);
        assert_eq!(
            find(window, "Review & save…").accessible_enabled(),
            Some(false)
        );
        assert_eq!(find(window, "Discard").accessible_enabled(), Some(false));
        assert!(!window.get_can_undo());
        assert!(!window.get_can_redo());
    }

    // @req-2.4 @req-12.2: each command is one card, labelled with its
    // source and the patients it touches; an agent's command, applied
    // through the layer's API, shows as one from the UI does.
    #[test]
    fn each_command_is_a_card_with_its_source_place_lines_and_patients() {
        let (_dir, session) = opened("pending-cards");
        let window = session.window();
        set(
            &session,
            "ct-001.dcm",
            PATIENTS_NAME,
            "NEW^NAME",
            Source::User,
        );
        let plan = file(&session, "rtplan-01.dcm");
        let ct = file(&session, "ct-002.dcm");
        session
            .apply_by_tool(
                CommandKind::SetValue,
                vec![
                    Edit::set_value(plan, ElementPath::top(0x300A_0002), "PLAN02"),
                    Edit::set_value(ct, ElementPath::top(PATIENTS_NAME), "B^C"),
                ],
                "bulk_edit",
            )
            .unwrap();

        assert_eq!(window.get_pending_totals(), "2 edits · 3 tags");
        assert_eq!(window.get_pending_count(), 2);
        let shown = cards(window);
        assert_eq!(shown.len(), 2);
        // The latest first.
        let agent = &shown[0];
        assert_eq!(agent.badge, "AGENT");
        assert!(agent.agent);
        assert_eq!(agent.tool, "bulk_edit", "@req-12.8: the tool is named");
        assert_eq!(agent.place, "2 files");
        assert_eq!(agent.title, "Set 2 values");
        assert_eq!(
            lines(agent),
            [
                "rtplan-01.dcm · RT Plan Label: PLAN01 → PLAN02".to_owned(),
                format!("ct-002.dcm · Patient's Name: {PATIENT_NAME} → B^C"),
            ]
        );
        assert_eq!(agent.patients, PATIENT_NAME);
        let user = &shown[1];
        assert_eq!(user.badge, "YOU");
        assert!(!user.agent);
        assert_eq!(user.tool, "", "the user's edit names no tool");
        assert_eq!(user.place, "CT-Sim");
        assert_eq!(user.title, "Set Patient's Name");
        assert_eq!(
            lines(user),
            [format!("Patient's Name: {PATIENT_NAME} → NEW^NAME")]
        );
        // Drawn in the inspector.
        assert!(exists(window, "Set 2 values"));
        assert!(exists(window, "AGENT"));
        assert_eq!(
            find(window, "Agent tool").accessible_value().as_deref(),
            Some("bulk_edit")
        );
        assert!(exists(window, "YOU"));
        assert!(!exists(window, "No pending changes"));
        assert_eq!(find(window, "Discard").accessible_enabled(), Some(true));
        assert_eq!(
            find(window, "Review & save…").accessible_enabled(),
            Some(true)
        );
        assert!(window.get_can_save());

        // Edit › Undo takes the agent's command back, as one from the UI.
        assert!(window.get_can_undo());
        window.invoke_undo();
        let shown = cards(window);
        assert_eq!(shown.len(), 1);
        assert_eq!(shown[0].badge, "YOU");
        assert!(window.get_can_redo());
    }

    // @req-2.4: Pending edits are labelled with the patients they touch,
    // and the list filters by patient.
    #[test]
    fn the_patient_select_filters_the_cards() {
        let (_dir, session) = opened("pending-filter");
        let window = session.window();
        set(
            &session,
            "rtplan-01.dcm",
            0x300A_0002,
            "PLAN02",
            Source::User,
        );
        // Moves the plan to another patient: it touches both.
        set(
            &session,
            "rtplan-01.dcm",
            PATIENT_ID_TAG,
            "OTHER-ID",
            Source::User,
        );
        // Moves the dose to the (no Patient ID) group.
        set(&session, "rtdose-01.dcm", PATIENT_ID_TAG, "", Source::User);

        // Both patients are named SYNTHETIC^CORPUS, so each shows its ID.
        assert_eq!(
            patients(window),
            [
                "All patients (2)".to_owned(),
                format!("{PATIENT_NAME} · OTHER-ID"),
                format!("{PATIENT_NAME} · {PATIENT_ID}"),
                "(no Patient ID)".to_owned(),
            ]
        );
        assert_eq!(cards(window).len(), 3);
        assert_eq!(
            cards(window)[0].patients,
            format!("{PATIENT_NAME} · {PATIENT_ID}, (no Patient ID)")
        );

        window.invoke_pending_patient_chosen(1);
        assert_eq!(window.get_pending_patient_index(), 1);
        let shown = cards(window);
        assert_eq!(shown.len(), 1);
        assert_eq!(
            lines(&shown[0]),
            [format!("Patient ID: {PATIENT_ID} → OTHER-ID")]
        );
        // The totals still count every patient's edits.
        assert_eq!(window.get_pending_totals(), "3 edits · 3 tags");

        window.invoke_pending_patient_chosen(3);
        assert_eq!(cards(window).len(), 1);
        window.invoke_pending_patient_chosen(2);
        assert_eq!(cards(window).len(), 3);
        window.invoke_pending_patient_chosen(0);
        assert_eq!(cards(window).len(), 3);

        // A patient no command touches any more goes back to all patients.
        window.invoke_pending_patient_chosen(1);
        window.invoke_undo();
        window.invoke_undo();
        assert_eq!(window.get_pending_patient_index(), 0);
        assert_eq!(cards(window).len(), 1);
    }

    // @req-4.3: Edit › Undo and Redo follow the history, by menu callback
    // and by Ctrl+Z / Ctrl+Y.
    #[test]
    fn undo_and_redo_are_enabled_as_the_history_allows() {
        let (_dir, session) = opened("pending-undo");
        let window = session.window();
        set(&session, "ct-001.dcm", PATIENTS_NAME, "FIRST", Source::User);
        set(
            &session,
            "ct-002.dcm",
            PATIENTS_NAME,
            "SECOND",
            Source::User,
        );
        set(&session, "ct-003.dcm", PATIENTS_NAME, "THIRD", Source::User);
        assert!(window.get_can_undo() && !window.get_can_redo());

        press_ctrl(window, 'z');
        press_ctrl(window, 'z');
        assert_eq!(session.workspace().pending().len(), 1);
        assert!(window.get_can_undo() && window.get_can_redo());
        press_ctrl(window, 'y');
        assert_eq!(session.workspace().pending().len(), 2);
        assert_eq!(cards(window).len(), 2);
        assert_eq!(window.get_pending_count(), 2);

        // A new command clears redo.
        set(&session, "ct-001.dcm", PATIENTS_NAME, "AGAIN", Source::User);
        assert!(!window.get_can_redo());
        assert!(!session.redo());

        while session.undo() {}
        assert!(!window.get_can_undo());
        assert!(window.get_can_redo());
        assert!(exists(window, "No pending changes"));
    }

    #[test]
    fn ctrl_z_in_the_search_field_does_not_undo_a_command() {
        let (_dir, session) = opened("pending-undo-search");
        let window = session.window();
        set(&session, "ct-001.dcm", PATIENTS_NAME, "FIRST", Source::User);
        window.invoke_focus_search();
        for text in ["a", "b"] {
            window
                .window()
                .dispatch_event(WindowEvent::KeyPressed { text: text.into() });
            window
                .window()
                .dispatch_event(WindowEvent::KeyReleased { text: text.into() });
        }
        press_ctrl(window, 'z');
        assert_eq!(session.workspace().pending().len(), 1);
        // The field took it for its own text.
        assert_ne!(window.get_tag_filter_text(), "ab");
    }

    // @req-4.3: *Discard* asks first, and confirmed, empties the list and the
    // history and shows the files as on disk.
    #[test]
    fn discard_asks_first_and_then_puts_the_files_back() {
        let (_dir, session) = opened("pending-discard");
        let window = session.window();
        let on_disk: Vec<_> = session
            .workspace()
            .files()
            .iter()
            .map(|f| f.file.clone())
            .collect();
        set(&session, "ct-001.dcm", PATIENTS_NAME, "FIRST", Source::User);
        set(
            &session,
            "rtplan-01.dcm",
            PATIENT_ID_TAG,
            "OTHER-ID",
            Source::Agent,
        );

        find(window, "Discard").mock_single_click(PointerEventButton::Left);
        assert!(exists(window, "Discard pending changes?"));
        assert!(exists(
            window,
            "2 edits go back to the files as they are on disk. This can't be undone."
        ));
        // Cancel keeps everything.
        find(window, "Cancel").mock_single_click(PointerEventButton::Left);
        assert!(!exists(window, "Discard pending changes?"));
        assert_eq!(session.workspace().pending().len(), 2);

        find(window, "Discard").mock_single_click(PointerEventButton::Left);
        card_button(window, "Discard").mock_single_click(PointerEventButton::Left);
        assert!(session.workspace().pending().is_empty());
        assert!(!window.get_can_undo() && !window.get_can_redo());
        assert!(exists(window, "No pending changes"));
        let now: Vec<_> = session
            .workspace()
            .files()
            .iter()
            .map(|f| f.file.clone())
            .collect();
        assert_eq!(now, on_disk);
        // The tree is regrouped back to one patient, with no pending dot.
        assert_eq!(
            window.get_status_left(),
            "1 patient · 1 study · 6 series · 10 instances"
        );
        assert!(
            window
                .get_tree_rows()
                .iter()
                .all(|row| row.dot != crate::ui::TreeDot::Pending)
        );
    }

    #[test]
    fn closing_with_nothing_pending_does_not_ask() {
        let (_dir, session) = opened("pending-close");
        let window = session.window();
        window.window().dispatch_event(WindowEvent::CloseRequested);
        assert!(!exists(window, "Close SigilEdit with pending changes?"));
    }

    // @req-4.3: closing with pending changes asks Save…, Discard or
    // Cancel; nothing is discarded silently.
    #[test]
    fn closing_with_pending_changes_asks_save_discard_or_cancel() {
        let (_dir, session) = opened("pending-close-edited");
        let window = session.window();
        set(&session, "ct-001.dcm", PATIENTS_NAME, "FIRST", Source::User);
        window.window().dispatch_event(WindowEvent::CloseRequested);
        assert!(exists(window, "Close SigilEdit with pending changes?"));
        assert!(exists(
            window,
            "1 edit is not saved. Save them, or discard them to close; the files on disk stay as they are."
        ));
        assert_eq!(
            card_button(window, "Save…").accessible_enabled(),
            Some(true)
        );
        find(window, "Cancel").mock_single_click(PointerEventButton::Left);
        assert!(!exists(window, "Close SigilEdit with pending changes?"));
        assert_eq!(session.workspace().pending().len(), 1);

        window.window().dispatch_event(WindowEvent::CloseRequested);
        card_button(window, "Discard").mock_single_click(PointerEventButton::Left);
        assert!(session.workspace().pending().is_empty());
    }

    #[test]
    fn the_collapsed_inspector_shows_the_count_badge() {
        let (_dir, session) = opened("pending-badge");
        let window = session.window();
        window.set_inspector_collapsed(true);
        slint::platform::update_timers_and_animations();
        assert!(!exists(window, "1 edit pending"));
        set(&session, "ct-001.dcm", PATIENTS_NAME, "FIRST", Source::User);
        assert!(exists(window, "1 edit pending"));
        set(
            &session,
            "ct-002.dcm",
            PATIENTS_NAME,
            "SECOND",
            Source::Agent,
        );
        assert!(exists(window, "2 edits pending"));
    }

    /// The MU session open, its photon plan's MU scaled by 1.1 through the
    /// dialog.
    fn scaled(test: &str) -> (SessionDir, Session) {
        let dir = SessionDir::with_files(test, test_corpus::mu_session(test_corpus::DEFAULT_SEED));
        let session = open_session(Rc::default());
        session.open_paths(vec![dir.path("patient")]);
        click(&session, "photon.dcm");
        let window = session.window();
        window.invoke_scale_mu_requested();
        window.invoke_scale_mu_value_edited("1.1".into());
        window.invoke_scale_mu_confirmed();
        assert_eq!(session.workspace().pending().len(), 1);
        (dir, session)
    }

    /// Clicks the patient tree's row of the file `name`.
    fn click(session: &Session, name: &str) {
        let index = session
            .window()
            .get_tree_rows()
            .iter()
            .find(|row| row.accessible.starts_with(name))
            .unwrap_or_else(|| panic!("a tree row {name:?}"))
            .index;
        session.window().invoke_tree_row_clicked(index);
    }

    fn stale(window: &AppWindow) -> Vec<String> {
        window
            .get_pending_stale()
            .iter()
            .map(|line| line.to_string())
            .collect()
    }

    fn banner(window: &AppWindow) -> Vec<String> {
        window
            .get_dose_banner()
            .iter()
            .map(|line| line.to_string())
            .collect()
    }

    const NOTE: &str =
        "RTDOSE “Plan dose” no longer matches the edited plan. It is not recalculated.";
    const BANNER: &str = "This dose no longer matches plan \"PHOTON\": its MU has pending \
                          edits. It is not recalculated.";

    // @req-5.7 @unit: pending changes flags the plan's dose, and undo,
    // redo, discard and save change the flag with the pending commands.
    #[test]
    fn an_mu_edit_flags_its_dose_until_undone_discarded_or_saved() {
        let (_dir, session) = scaled("pending-stale");
        let window = session.window();
        assert_eq!(stale(window), [NOTE]);
        assert!(exists(window, NOTE));
        assert!(exists(window, "Stale doses"));
        assert!(session.undo());
        assert!(stale(window).is_empty());
        assert!(!exists(window, "Stale doses"));
        assert!(session.redo());
        assert_eq!(stale(window), [NOTE]);
        session.discard();
        assert!(stale(window).is_empty());
        // Scaled again, then saved: what Save calls once the files are
        // written.
        window.invoke_scale_mu_requested();
        window.invoke_scale_mu_value_edited("2".into());
        window.invoke_scale_mu_confirmed();
        assert_eq!(stale(window), [NOTE]);
        session.clear_history();
        assert!(stale(window).is_empty());
    }

    // @req-5.7 @unit: a tag edit of the plan does not flag its dose.
    #[test]
    fn a_tag_edit_of_the_plan_does_not_flag() {
        let dir = SessionDir::with_files(
            "pending-stale-tag",
            test_corpus::mu_session(test_corpus::DEFAULT_SEED),
        );
        let session = open_session(Rc::default());
        session.open_paths(vec![dir.path("patient")]);
        set(&session, "photon.dcm", 0x300A_0002, "RENAMED", Source::User);
        assert!(stale(session.window()).is_empty());
    }

    // @req-5.7 @unit: the dose view's banner shows on the flagged dose only,
    // and goes with the edit; the dose itself is never changed.
    #[test]
    fn the_dose_view_banner_shows_on_the_flagged_dose_only() {
        let (_dir, session) = scaled("pending-stale-banner");
        let window = session.window();
        let dose = file(&session, "photon-dose.dcm");
        let before = session.workspace().get(dose).unwrap().file.clone();
        click(&session, "photon-dose.dcm");
        assert_eq!(banner(window), [BANNER]);
        assert!(exists(window, BANNER));
        click(&session, "electron-dose.dcm");
        assert!(banner(window).is_empty());
        assert!(!exists(window, "Stale dose"));
        click(&session, "photon-dose.dcm");
        assert!(session.undo());
        assert!(banner(window).is_empty());
        assert!(session.redo());
        assert_eq!(banner(window), [BANNER]);
        assert_eq!(session.workspace().get(dose).unwrap().file, before);
        assert!(!session.workspace().pending_files().contains(&dose));
    }

    #[test]
    fn the_section_fits_the_minimum_window_in_both_themes() {
        let (_dir, session) = opened("pending-fit");
        let window = session.window();
        set(
            &session,
            "ct-001.dcm",
            PATIENTS_NAME,
            "A VERY LONG NAME^THAT WRAPS ON THE CARD",
            Source::Agent,
        );
        for theme in [ThemeChoice::Dark, ThemeChoice::Light] {
            window.invoke_choose_theme(theme);
            slint::platform::update_timers_and_animations();
            for label in [
                "Pending changes",
                "Set Patient's Name",
                "Discard",
                "Review & save…",
                "Patient",
            ] {
                let element = find(window, label);
                let (at, size) = (element.absolute_position(), element.size());
                assert!(size.width > 0.0, "{label}");
                assert!(at.x + size.width <= 1024.0, "{theme:?}: {label}");
            }
        }
    }

    // @req-5.7 @req-1.12 @req-1.13: the pending strip and the dose view's
    // banner fit the 1024 × 700 window in both themes.
    #[test]
    fn the_stale_strip_and_banner_fit_the_minimum_window_in_both_themes() {
        let (_dir, session) = scaled("pending-stale-fit");
        let window = session.window();
        click(&session, "photon-dose.dcm");
        for theme in [ThemeChoice::Dark, ThemeChoice::Light] {
            window.invoke_choose_theme(theme);
            slint::platform::update_timers_and_animations();
            for label in ["Stale doses", "Stale dose", NOTE, BANNER] {
                let element = find(window, label);
                let (at, size) = (element.absolute_position(), element.size());
                assert!(size.width > 0.0 && size.height > 0.0, "{theme:?}: {label}");
                assert!(at.x + size.width <= 1024.0, "{theme:?}: {label}");
                assert!(at.y + size.height <= 700.0, "{theme:?}: {label}");
            }
        }
    }

    // @req-5.7 @req-1.12 @req-1.13: with the stale-dose strip and more cards
    // than the column holds, the cards scroll and *Review & save…* and
    // *Discard* stay below them, inside the 1024 × 700 window, in both
    // themes.
    #[test]
    fn review_and_save_stays_in_view_below_many_cards() {
        let (_dir, session) = scaled("pending-review-in-view");
        let window = session.window();
        for (index, name) in ["ct-001.dcm", "ct-002.dcm", "ct-003.dcm"]
            .iter()
            .enumerate()
        {
            for (tag, value) in [(PATIENTS_NAME, "NAME"), (PATIENT_ID_TAG, "ID")] {
                set(
                    &session,
                    name,
                    tag,
                    &format!("{value} {index}"),
                    Source::User,
                );
            }
        }
        assert_eq!(session.workspace().pending().len(), 7);
        click(&session, "photon-dose.dcm");
        for theme in [ThemeChoice::Dark, ThemeChoice::Light] {
            window.invoke_choose_theme(theme);
            slint::platform::update_timers_and_animations();
            let strip = find(window, "Stale doses");
            let strip_bottom = strip.absolute_position().y + strip.size().height;
            for label in ["Review & save…", "Discard"] {
                let element = find(window, label);
                let (at, size) = (element.absolute_position(), element.size());
                assert!(size.width > 0.0 && size.height > 0.0, "{theme:?}: {label}");
                assert!(at.x + size.width <= 1024.0, "{theme:?}: {label}");
                assert!(
                    at.y + size.height <= 700.0,
                    "{theme:?}: {label} at {at:?}, {size:?}"
                );
                assert!(
                    at.y >= strip_bottom,
                    "{theme:?}: {label} is below the strip"
                );
            }
        }
        // The button still opens the save dialog.
        find(window, "Review & save…").mock_single_click(PointerEventButton::Left);
        assert!(window.get_save_open());
    }
}
