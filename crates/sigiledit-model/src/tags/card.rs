// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The tag info card (requirement 3.8): what the bundled DICOM Standard says
//! about one element at its place in a file, and the state of the file's
//! value, as plain data a UI draws.
//!
//! - The file's SOP Class UID (0008,0016) gives its IOD; the element's path
//!   of tags gives every place the IOD's modules define it
//!   ([`sigiledit_standard::locate`]), each with its module and the Type
//!   that applies there.
//! - A 1C or 2C attribute's condition comes from the attribute's
//!   description, which the 1C/2C worklist's rows point to;
//!   [`pick_required_if`] keeps its *Required …* sentences.
//! - The definition text comes through [`Definitions`], so the card can be
//!   built, and tested, with or without the text quoted from the Standard
//!   (the `standard-text` feature, off by default). Without it, the card
//!   cites where the Standard defines the attribute, *PS3.3 C.8.8.14, Table
//!   C.8-50*, with a link to that table, in place of the definition and of
//!   the condition ([`Definition::Cited`], [`ConditionText::Cited`]).
//! - The links point at the pinned edition's pages on dicom.nema.org, and
//!   at Innolitics as a secondary link. Nothing here opens them, and nothing
//!   here goes over the network: every fact is bundled.
//!
//! An element the Standard does not define at its place (File Meta
//! Information, a private element, a file of an unknown SOP Class, or an
//! attribute that is not in the IOD there) still has a card, with what the
//! dictionaries say of it and why it is not defined ([`NotDefined`]).

use sigiledit_dicom::{DicomFile, Element, Value};
use sigiledit_standard::{
    self as standard, Citation, Description, Iod, Location, ModuleAttribute, Pin, ValueKind,
};

use super::path::{NodePath, Part};
use super::private_dict::PrivateDictionaries;
use super::rows::{naming, shown_vr, tag_text};
use crate::adding::AddTarget;
use crate::compliance::Finding;
use crate::text::{charset_of, string};

/// (0008,0016) SOP Class UID.
const SOP_CLASS_UID: u32 = 0x0008_0016;

/// Where the Innolitics links start.
pub const INNOLITICS: &str = "https://dicom.innolitics.com/ciods/";

/// The *Compliance* line before a check's results are in.
pub const NOT_CHECKED_YET: &str = "Not checked yet";

/// Where the definition text of a module attribute comes from: the text
/// quoted from the Standard, or nothing when the build leaves it out.
#[derive(Clone, Copy)]
pub struct Definitions {
    lookup: Option<fn(&ModuleAttribute) -> Option<&'static Description>>,
}

impl Definitions {
    /// The definition text this build bundles: the Standard's text when
    /// [`sigiledit_standard::has_text`] (the `standard-text` feature), and
    /// otherwise none.
    pub fn bundled() -> Self {
        if standard::has_text() {
            Definitions {
                lookup: Some(standard::description_of),
            }
        } else {
            Self::not_bundled()
        }
    }

    /// No definition text: as a build without `standard-text`.
    pub fn not_bundled() -> Self {
        Definitions { lookup: None }
    }

    /// Whether definition text is bundled.
    pub fn is_bundled(&self) -> bool {
        self.lookup.is_some()
    }

    /// The description of `row`: `None` when no text is bundled, and
    /// `Some(None)` when it is but the row has none.
    fn of(&self, row: &ModuleAttribute) -> Option<Option<&'static Description>> {
        self.lookup.map(|lookup| lookup(row))
    }
}

impl std::fmt::Debug for Definitions {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Definitions")
            .field("bundled", &self.is_bundled())
            .finish()
    }
}

/// The definition text of the attribute at its place.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Definition {
    /// Its paragraphs.
    Text(Vec<String>),
    /// Definition text is bundled, but there is none for this attribute
    /// here.
    NoText,
    /// This build bundles no definition text: where the Standard defines
    /// the attribute, with a link to it.
    Cited(Citation),
}

/// The condition of a placement.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ConditionText {
    /// A 1C or 2C attribute's condition.
    Text(String),
    /// Not a 1C or 2C attribute: *None.* with what the Type means.
    NotApplicable(&'static str),
    /// A 1C or 2C attribute whose condition has no text in the bundled data.
    NoText,
    /// A 1C or 2C attribute, in a build without the Standard's text: where
    /// the Standard states its condition, with a link to it.
    Cited(Citation),
}

/// A citation as a link: its text, and the table's page.
fn citation_link(citation: &Citation) -> Link {
    Link {
        label: citation.text(),
        url: citation.url.clone(),
    }
}

/// One place the IOD defines the attribute: a module and the attribute's
/// Type there.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Placement {
    /// The IOD's name, such as `RT Plan`.
    pub iod_name: String,
    /// The module's name, such as `RT Beams`.
    pub module: String,
    /// The label of the module's table, such as `C.8-50`.
    pub module_table: String,
    /// The Type here: `1`, `1C`, `2`, `2C` or `3`; empty in a table with no
    /// Type column.
    pub attribute_type: String,
    /// The condition that applies here.
    pub condition: ConditionText,
}

/// One enumerated value or defined term.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Term {
    /// The value, such as `STATIC`.
    pub value: String,
    /// Enumerated value or defined term.
    pub kind: ValueKind,
    /// 0 when it applies to every value, n when to Value n only.
    pub position: u32,
}

/// The state of the element's value in the file (*In this file*).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ValueState {
    /// The element is there with a value.
    Present,
    /// The element is there with no value: zero length, padding only, or a
    /// sequence with no items.
    Empty,
    /// The element is not in the file.
    Missing,
}

impl ValueState {
    /// *Present*, *Empty* or *Missing*.
    pub fn text(self) -> &'static str {
        match self {
            ValueState::Present => "Present",
            ValueState::Empty => "Empty",
            ValueState::Missing => "Missing",
        }
    }

    /// Whether the state is drawn as a warning: empty or missing.
    pub fn warns(self) -> bool {
        self != ValueState::Present
    }
}

/// Whether one of the file's values is one of the listed terms.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TermResult {
    /// The value, without padding.
    pub value: String,
    /// Enumerated when an enumerated list applies to the value, otherwise
    /// defined.
    pub kind: ValueKind,
    /// Whether the value is one of them.
    pub listed: bool,
    /// The value's number among the element's values, from 1.
    pub number: u32,
}

impl TermResult {
    /// *STATIC is an enumerated value*, *FOO is not an enumerated value*, or
    /// the same for a defined term.
    pub fn text(&self) -> String {
        let what = match self.kind {
            ValueKind::Enumerated => "an enumerated value",
            ValueKind::Defined => "a listed defined term",
        };
        let is = if self.listed { "is" } else { "is not" };
        format!("{} {is} {what}", self.value)
    }
}

/// The file's values checked against the attribute's terms.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TermCheck {
    /// One result per value a list applies to, in value order.
    pub results: Vec<TermResult>,
}

impl TermCheck {
    /// The results, `; ` between.
    pub fn text(&self) -> String {
        self.results
            .iter()
            .map(TermResult::text)
            .collect::<Vec<_>>()
            .join("; ")
    }

    /// Whether a value is not one of the enumerated values.
    pub fn breaks_enumeration(&self) -> bool {
        self.results
            .iter()
            .any(|r| r.kind == ValueKind::Enumerated && !r.listed)
    }
}

/// A link to the Standard.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Link {
    /// What the link reads.
    pub label: String,
    /// Where it goes.
    pub url: String,
}

/// The card's links.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CardLinks {
    /// The PS3.3 table of the module, or Annex A where no module and no
    /// dictionary entry defines the element.
    pub ps33: Option<Link>,
    /// The element's PS3.6 entry.
    pub ps36: Option<Link>,
    /// *View on Innolitics*, a secondary link, for an attribute defined here.
    pub innolitics: Option<String>,
}

impl CardLinks {
    /// Every URL of the card, for checking that a link the UI asks to open
    /// is one of them.
    pub fn urls(&self) -> Vec<&str> {
        let mut urls: Vec<&str> = [&self.ps33, &self.ps36]
            .into_iter()
            .flatten()
            .map(|link| link.url.as_str())
            .collect();
        urls.extend(self.innolitics.as_deref());
        urls
    }
}

/// Why the Standard does not define an element at its place.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NotDefined {
    /// A File Meta Information element, which PS3.10 defines, not an IOD.
    FileMeta,
    /// A private element, with its Private Creator if its block is
    /// reserved.
    Private {
        /// The Private Creator.
        creator: Option<String>,
    },
    /// The file's SOP Class is not in the bundled data, or it has none.
    UnknownSopClass,
    /// The IOD has no attribute at this path.
    NotInIod {
        /// The IOD's name, such as `RT Plan`.
        iod_name: String,
    },
}

impl NotDefined {
    /// What the card says.
    pub fn note(&self) -> String {
        match self {
            NotDefined::FileMeta => {
                "File Meta Information: defined by PS3.10, not by an IOD.".to_owned()
            }
            NotDefined::Private {
                creator: Some(creator),
            } => format!("Private element of {creator}; not defined by the DICOM Standard."),
            NotDefined::Private { creator: None } => {
                "Private element; not defined by the DICOM Standard.".to_owned()
            }
            NotDefined::UnknownSopClass => {
                "The file's SOP Class is not in the bundled standard, so no IOD defines this attribute here."
                    .to_owned()
            }
            NotDefined::NotInIod { iod_name } => {
                format!("Not defined in the {iod_name} IOD at this location.")
            }
        }
    }
}

/// Everything the info card of one element shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TagCard {
    /// IOD › module › sequence [item] › attribute, one segment each; without
    /// IOD and module where the attribute is not defined there.
    pub path: Vec<String>,
    /// The dictionary name.
    pub name: String,
    /// The tag, `(gggg,eeee)`.
    pub tag: String,
    /// The keyword.
    pub keyword: String,
    /// The VR, as the tag tree shows it.
    pub vr: String,
    /// The VR's name, such as `Decimal String`; empty for a VR PS3.5 does
    /// not define.
    pub vr_name: String,
    /// The dictionary VM.
    pub vm: String,
    /// Every place the IOD defines the attribute at this path, in IOD order.
    /// Empty when it is not defined here.
    pub placements: Vec<Placement>,
    /// The definition text, of the first placement.
    pub definition: Definition,
    /// The enumerated values and defined terms of the first placement.
    pub terms: Vec<Term>,
    /// The state of the value.
    pub state: ValueState,
    /// The file's values checked against `terms`; `None` with no terms.
    pub term_check: Option<TermCheck>,
    /// The links to the Standard.
    pub links: CardLinks,
    /// The bundled edition, such as `2026c`.
    pub edition: String,
    /// Why the attribute is not defined here; `None` when it is.
    pub not_defined: Option<NotDefined>,
    /// A private element's Private Creator.
    pub private_creator: Option<String>,
    /// The compliance findings on the element, each a rule it breaks with
    /// its source; `None` until the card is given the results of a check
    /// ([`TagCard::with_findings`]).
    pub compliance: Option<Vec<ComplianceEntry>>,
    /// The ids of the IHE-RO profiles the element was checked against
    /// besides the DICOM rules, such as `BRTO-II`, set by
    /// [`TagCard::with_profiles`]; empty with none selected.
    pub profiles: Vec<&'static str>,
}

/// One rule an element breaks, as the card's *Compliance* line names it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ComplianceEntry {
    /// The short label: *Missing*, *VR*, …
    pub label: String,
    /// The rule, its source and what is wrong: *DICOM PS3.3 Table C.7-5a:
    /// Modality is Type 1 in the General Series Module: …*
    pub rule: String,
    /// The source: *PS3.3 2026c · Table C.7-5a*.
    pub citation: String,
}

impl TagCard {
    /// The card with the compliance `findings` on its element: none when
    /// the element breaks no rule.
    pub fn with_findings(mut self, findings: &[&Finding]) -> Self {
        self.compliance = Some(
            findings
                .iter()
                .map(|finding| ComplianceEntry {
                    label: finding.label.clone(),
                    rule: finding.message.clone(),
                    citation: finding.citation.clone(),
                })
                .collect(),
        );
        self
    }

    /// The card naming the IHE-RO `profiles` (their ids) the element was
    /// checked against besides the DICOM rules, as the *Compliance* line
    /// reads when it breaks no rule.
    pub fn with_profiles(mut self, profiles: Vec<&'static str>) -> Self {
        self.profiles = profiles;
        self
    }

    /// The *Compliance* line: one line per rule the element breaks, naming
    /// the rule and its source, a PS3.3 section or an IHE-RO section, or
    /// *No issues under DICOM 2026c*, followed by the profiles checked
    /// (*No issues under DICOM 2026c, BRTO-II, TPPC*). *Not checked yet*
    /// before a check's results are given.
    pub fn compliance_lines(&self) -> Vec<String> {
        match &self.compliance {
            None => vec![NOT_CHECKED_YET.to_owned()],
            Some(entries) if entries.is_empty() => {
                let mut checked = vec![format!("DICOM {}", self.edition)];
                checked.extend(self.profiles.iter().map(|id| (*id).to_owned()));
                vec![format!("No issues under {}", checked.join(", "))]
            }
            Some(entries) => entries.iter().map(|entry| entry.rule.clone()).collect(),
        }
    }

    /// Whether the *Compliance* line is drawn as a warning: the element
    /// breaks a rule.
    pub fn compliance_warns(&self) -> bool {
        self.compliance
            .as_ref()
            .is_some_and(|entries| !entries.is_empty())
    }

    /// Whether the Standard defines the attribute here.
    pub fn defined_here(&self) -> bool {
        self.not_defined.is_none()
    }

    /// *Type 1C here*, for the first placement; `None` when it is not
    /// defined here or its table has no Type.
    pub fn type_chip(&self) -> Option<String> {
        let first = self.placements.first()?;
        (!first.attribute_type.is_empty()).then(|| format!("Type {} here", first.attribute_type))
    }

    /// The *Module* field: the first placement's module, then any other
    /// placements with their Types. Empty when not defined here.
    pub fn module_text(&self) -> String {
        let Some((first, others)) = self.placements.split_first() else {
            return String::new();
        };
        let mut text = first.module.clone();
        for other in others {
            if other.attribute_type.is_empty() {
                text.push_str(&format!("; also {}", other.module));
            } else {
                text.push_str(&format!(
                    "; also {} (Type {})",
                    other.module, other.attribute_type
                ));
            }
        }
        text
    }

    /// The *Condition* line, of the first placement; `None` when not
    /// defined here.
    pub fn condition_text(&self) -> Option<String> {
        let first = self.placements.first()?;
        Some(match &first.condition {
            ConditionText::Text(text) => text.clone(),
            ConditionText::NotApplicable(note) => (*note).to_owned(),
            ConditionText::NoText => "The bundled standard has no text for it. See PS3.3.".into(),
            ConditionText::Cited(citation) => citation.text(),
        })
    }

    /// The *Condition* line as a link, when it cites the Standard in place
    /// of its text: *PS3.3 C.8.8.14, Table C.8-50*, to that table.
    pub fn condition_link(&self) -> Option<Link> {
        match &self.placements.first()?.condition {
            ConditionText::Cited(citation) => Some(citation_link(citation)),
            _ => None,
        }
    }

    /// The definition as the card shows it: its text, or where the
    /// Standard defines the attribute.
    pub fn definition_text(&self) -> String {
        match &self.definition {
            Definition::Text(paragraphs) => paragraphs.join("\n"),
            Definition::NoText => "The bundled standard has no definition text here.".into(),
            Definition::Cited(citation) => citation.text(),
        }
    }

    /// The definition as a link, when it cites the Standard in place of its
    /// text: *PS3.3 C.8.8.14, Table C.8-50*, to that table.
    pub fn definition_link(&self) -> Option<Link> {
        match &self.definition {
            Definition::Cited(citation) => Some(citation_link(citation)),
            _ => None,
        }
    }

    /// Every URL the card can open: its links, and its citations of the
    /// Standard. A link the UI asks to open must be one of them.
    pub fn urls(&self) -> Vec<String> {
        let mut urls: Vec<String> = self.links.urls().into_iter().map(str::to_owned).collect();
        urls.extend(
            [self.definition_link(), self.condition_link()]
                .into_iter()
                .flatten()
                .map(|link| link.url),
        );
        urls
    }

    /// The *In this file* field: the state, then what [`TermCheck`] found.
    pub fn in_this_file(&self) -> String {
        match &self.term_check {
            Some(check) if self.state == ValueState::Present => {
                format!("{}: {}", self.state.text(), check.text())
            }
            _ => self.state.text().to_owned(),
        }
    }

    /// Whether *In this file* is drawn as a warning: the value is empty or
    /// missing, or is not one of the enumerated values.
    pub fn state_warns(&self) -> bool {
        self.state.warns()
            || self
                .term_check
                .as_ref()
                .is_some_and(TermCheck::breaks_enumeration)
    }
}

/// The info card of the element at `path` of `file`, private elements named
/// by `dictionaries`, with definition text from `definitions`. `None` for an
/// item, which has no card, and for a path that does not resolve.
pub fn card(
    file: &DicomFile,
    path: &NodePath,
    dictionaries: &PrivateDictionaries,
    definitions: Definitions,
) -> Option<TagCard> {
    if path.is_item() {
        return None;
    }
    let element = path.element(file)?;
    let naming = naming(element, dictionaries);
    let vr = shown_vr(element, &naming);
    let vr_name = standard::vr::rule(&vr)
        .map(|rule| rule.name.clone())
        .unwrap_or_default();
    let private = (element.tag >> 16) % 2 == 1;
    let iod = iod_of(file);

    let located = match (&iod, path.part, private) {
        (Some((table, _)), Part::Body, false) => standard::locate(table, &path.tag_path()),
        _ => Vec::new(),
    };
    let not_defined = if path.part == Part::Meta {
        Some(NotDefined::FileMeta)
    } else if private {
        Some(NotDefined::Private {
            creator: element.private_creator.clone(),
        })
    } else if let Some((_, iod_name)) = &iod {
        located.is_empty().then(|| NotDefined::NotInIod {
            iod_name: iod_name.clone(),
        })
    } else {
        Some(NotDefined::UnknownSopClass)
    };

    let placements: Vec<Placement> = located
        .iter()
        .map(|(iod, location)| placement(iod, location, definitions))
        .collect();
    let first = located.first();
    let definition = definition_of(first.map(|(_, location)| location), definitions);
    let terms = first
        .map(|(_, location)| terms_at(location))
        .unwrap_or_default();
    let term_check = term_check(&values(file, path), &terms);
    let entry = (!private).then(|| standard::element(element.tag)).flatten();

    Some(TagCard {
        path: card_path(
            placements.first().map(|p| p.iod_name.as_str()),
            placements.first().map(|p| p.module.as_str()),
            file,
            path,
            dictionaries,
        ),
        name: naming.name,
        tag: tag_text(element.tag),
        keyword: naming.keyword,
        vr,
        vr_name,
        vm: naming.vm,
        links: links(standard::pin(), placements.first(), entry, &path.tag_path()),
        placements,
        definition,
        terms,
        state: value_state(file, path),
        term_check,
        edition: standard::pin().edition.clone(),
        not_defined,
        private_creator: if private {
            element.private_creator.clone()
        } else {
            None
        },
        compliance: None,
        profiles: Vec::new(),
    })
}

/// The info card of the standard attribute `tag`, which `file` lacks at
/// `target`, the place a compliance check found it missing: what the
/// Standard and the dictionary say of it there, *Missing* in this file,
/// with definition text from `definitions`. `None` for a tag the
/// dictionary does not know, and a place not in the file.
pub fn missing_card(
    file: &DicomFile,
    target: &AddTarget,
    tag: u32,
    definitions: Definitions,
) -> Option<TagCard> {
    let entry = standard::element(tag)?;
    let mut tags: Vec<u32> = target
        .item
        .as_ref()
        .map(NodePath::tag_path)
        .unwrap_or_default();
    if let Some(item) = &target.item {
        item.item(file)?;
    }
    tags.push(tag);
    let iod = iod_of(file);
    let located = match &iod {
        Some((table, _)) => standard::locate(table, &tags),
        None => Vec::new(),
    };
    let not_defined = match &iod {
        Some((_, iod_name)) => located.is_empty().then(|| NotDefined::NotInIod {
            iod_name: iod_name.clone(),
        }),
        None => Some(NotDefined::UnknownSopClass),
    };
    let placements: Vec<Placement> = located
        .iter()
        .map(|(iod, location)| placement(iod, location, definitions))
        .collect();
    let first = located.first();
    let definition = definition_of(first.map(|(_, location)| location), definitions);
    let terms = first
        .map(|(_, location)| terms_at(location))
        .unwrap_or_default();
    let mut path = match &target.item {
        Some(item) => card_path(
            placements.first().map(|p| p.iod_name.as_str()),
            placements.first().map(|p| p.module.as_str()),
            file,
            item,
            &PrivateDictionaries::new(),
        ),
        None => placements
            .first()
            .map(|p| vec![p.iod_name.clone(), format!("{} Module", p.module)])
            .unwrap_or_default(),
    };
    path.push(entry.name.clone());
    Some(TagCard {
        path,
        name: entry.name.clone(),
        tag: tag_text(tag),
        keyword: entry.keyword.clone(),
        vr: entry.vr.first().cloned().unwrap_or_default(),
        vr_name: entry
            .vr
            .first()
            .and_then(|vr| standard::vr::rule(vr))
            .map(|rule| rule.name.clone())
            .unwrap_or_default(),
        vm: entry.vm.clone(),
        links: links(standard::pin(), placements.first(), Some(entry), &tags),
        placements,
        definition,
        terms,
        state: ValueState::Missing,
        term_check: None,
        edition: standard::pin().edition.clone(),
        not_defined,
        private_creator: None,
        compliance: None,
        profiles: Vec::new(),
    })
}

/// The definition of the attribute at `location`, from `definitions`, or
/// its citation when they hold no text.
fn definition_of(location: Option<&Location<'static>>, definitions: Definitions) -> Definition {
    let Some(location) = location else {
        return Definition::NoText;
    };
    match definitions.of(location.row) {
        None => Definition::Cited(standard::citation_of(location.row)),
        Some(Some(description)) if !description.paragraphs.is_empty() => {
            Definition::Text(description.paragraphs.clone())
        }
        Some(_) => Definition::NoText,
    }
}

/// The IOD of `file`, from its SOP Class UID: the label of its module table
/// and its name.
pub(crate) fn iod_of(file: &DicomFile) -> Option<(String, String)> {
    let uid = string(&file.body, SOP_CLASS_UID, &charset_of(file))?;
    let table = standard::sop_class(&uid)?.iod.clone();
    let name = standard::iod_modules(&table).first()?.iod_name.clone();
    Some((table, name))
}

fn placement(iod: &Iod, location: &Location<'static>, definitions: Definitions) -> Placement {
    let attribute_type = location.row.attribute_type.clone();
    let condition = if attribute_type.ends_with('C') {
        condition_for(location, definitions)
    } else {
        ConditionText::NotApplicable(type_note(&attribute_type))
    };
    Placement {
        iod_name: iod.iod_name.clone(),
        module: iod.module.clone(),
        module_table: iod.module_table.clone(),
        attribute_type,
        condition,
    }
}

/// *None.* and what a Type that is not 1C or 2C means.
pub fn type_note(attribute_type: &str) -> &'static str {
    match attribute_type {
        "1" => "None. Type 1: must be present with a value.",
        "2" => "None. Type 2: must be present, may be empty.",
        "3" => "None. Type 3: optional.",
        _ => "None.",
    }
}

/// The condition of the 1C or 2C attribute at `location`: the attribute's
/// description from `definitions`, cut to its *Required …* sentences by
/// [`pick_required_if`]. That is the text a 1C/2C worklist row gives, as
/// it points to the attribute's own row. Without the Standard's text,
/// where the Standard states it.
pub fn condition_for(location: &Location<'static>, definitions: Definitions) -> ConditionText {
    let paragraphs = match definitions.of(location.row) {
        None => return ConditionText::Cited(standard::citation_of(location.row)),
        Some(None) => return ConditionText::NoText,
        Some(Some(description)) => &description.paragraphs,
    };
    let text = pick_required_if(paragraphs);
    if text.is_empty() {
        ConditionText::NoText
    } else {
        ConditionText::Text(text)
    }
}

/// The condition in an attribute's description: from the first sentence
/// that starts *Required* (*Required if …*, *Required when …*, *Required
/// for …*) to the end of its paragraph. When no sentence does, the whole
/// text, a line per paragraph.
pub fn pick_required_if(paragraphs: &[String]) -> String {
    for paragraph in paragraphs {
        let start = if paragraph.starts_with("Required ") {
            Some(0)
        } else {
            paragraph
                .match_indices(". Required ")
                .next()
                .map(|(index, _)| index + 2)
        };
        if let Some(start) = start {
            return paragraph[start..].trim().to_owned();
        }
    }
    paragraphs
        .iter()
        .map(|paragraph| paragraph.trim())
        .filter(|paragraph| !paragraph.is_empty())
        .collect::<Vec<_>>()
        .join("\n")
}

/// The terms of the attribute at `location`, each once.
pub(crate) fn terms_at(location: &Location<'static>) -> Vec<Term> {
    let mut terms: Vec<Term> = Vec::new();
    for value in standard::values_at(location) {
        let term = Term {
            value: value.value.clone(),
            kind: value.kind,
            position: value.position,
        };
        if !terms.contains(&term) {
            terms.push(term);
        }
    }
    terms
}

/// The terms as the card lists them: one line per kind, *Enumerated
/// values:* first, each with its values, `, ` between. Where a list applies
/// to one value only, it reads *Value n: …*, `; ` between the positions.
pub fn terms_lines(terms: &[Term]) -> Vec<(String, String)> {
    let mut lines = Vec::new();
    for (kind, label) in [
        (ValueKind::Enumerated, "Enumerated values:"),
        (ValueKind::Defined, "Defined terms:"),
    ] {
        let of_kind: Vec<&Term> = terms.iter().filter(|t| t.kind == kind).collect();
        if of_kind.is_empty() {
            continue;
        }
        let mut positions: Vec<u32> = of_kind.iter().map(|t| t.position).collect();
        positions.sort_unstable();
        positions.dedup();
        let groups: Vec<String> = positions
            .iter()
            .map(|&position| {
                let values = of_kind
                    .iter()
                    .filter(|t| t.position == position)
                    .map(|t| t.value.as_str())
                    .collect::<Vec<_>>()
                    .join(", ");
                if position == 0 {
                    values
                } else {
                    format!("Value {position}: {values}")
                }
            })
            .collect();
        lines.push((label.to_owned(), groups.join("; ")));
    }
    lines
}

/// The values of the element at `path`, decoded in the file's character
/// set, split at `\` and without padding. Empty for a sequence, binary
/// data and a path that does not resolve.
fn values(file: &DicomFile, path: &NodePath) -> Vec<String> {
    let Some(element) = path.element(file) else {
        return Vec::new();
    };
    let Value::Bytes(bytes) = &element.value else {
        return Vec::new();
    };
    let vr = element.vr.as_str().unwrap_or("UN");
    let text_vr = standard::vr::rule(vr).is_some_and(|rule| rule.unit_size.is_none());
    if !text_vr || vr == "SQ" {
        return Vec::new();
    }
    let text = charset_of(file)
        .decode(vr, bytes)
        .unwrap_or_else(|_| String::from_utf8_lossy(bytes).into_owned());
    text.split('\\')
        .map(|value| value.trim_matches(|c| c == '\0' || c == ' ').to_owned())
        .collect()
}

/// Whether each of `values` is one of `terms`: a list at position 0 applies
/// to every value, one at position n to Value n only, and an enumerated
/// list wins over defined terms for the same value. Values no list applies
/// to, and empty values, are left out. `None` when there are no terms, or
/// no value to check.
pub fn term_check(values: &[String], terms: &[Term]) -> Option<TermCheck> {
    if terms.is_empty() {
        return None;
    }
    let mut results = Vec::new();
    for (index, value) in values.iter().enumerate() {
        if value.is_empty() {
            continue;
        }
        let number = index as u32 + 1;
        let applies: Vec<&Term> = terms
            .iter()
            .filter(|t| t.position == 0 || t.position == number)
            .collect();
        let enumerated: Vec<&&Term> = applies
            .iter()
            .filter(|t| t.kind == ValueKind::Enumerated)
            .collect();
        let (kind, listed) = if enumerated.is_empty() {
            if applies.is_empty() {
                continue;
            }
            (
                ValueKind::Defined,
                applies.iter().any(|t| term_matches(&t.value, value)),
            )
        } else {
            (
                ValueKind::Enumerated,
                enumerated.iter().any(|t| term_matches(&t.value, value)),
            )
        };
        results.push(TermResult {
            value: value.clone(),
            kind,
            listed,
            number,
        });
    }
    (!results.is_empty()).then_some(TermCheck { results })
}

/// Whether `value` is the term `term`: the same text, or for a term the
/// Standard writes in hexadecimal, such as `0001H` for Pixel
/// Representation, the same number written in decimal, as a binary value
/// reads.
fn term_matches(term: &str, value: &str) -> bool {
    if term == value {
        return true;
    }
    let Some(hex) = term.strip_suffix('H') else {
        return false;
    };
    match (u64::from_str_radix(hex, 16), value.parse::<u64>()) {
        (Ok(term), Ok(value)) => term == value,
        _ => false,
    }
}

/// The state of the value at `path`: *Missing* when the path does not
/// resolve, *Empty* for a zero-length or padding-only text value or a
/// sequence with no items, and *Present* otherwise.
pub fn value_state(file: &DicomFile, path: &NodePath) -> ValueState {
    let Some(element) = path.element(file) else {
        return ValueState::Missing;
    };
    if path.is_item() {
        return if path.item(file).is_some() {
            ValueState::Present
        } else {
            ValueState::Missing
        };
    }
    element_state(element)
}

/// The state of `element`'s value: *Empty* for a zero-length or
/// padding-only text value or a sequence with no items, and *Present*
/// otherwise.
pub(crate) fn element_state(element: &Element) -> ValueState {
    match &element.value {
        Value::Sequence(sequence) if sequence.items.is_empty() => ValueState::Empty,
        Value::Bytes(bytes) if bytes.is_empty() => ValueState::Empty,
        Value::Bytes(bytes) => {
            let text_vr = element
                .vr
                .as_str()
                .and_then(standard::vr::rule)
                .is_some_and(|rule| rule.unit_size.is_none());
            if text_vr && bytes.iter().all(|&b| b == b' ' || b == 0) {
                ValueState::Empty
            } else {
                ValueState::Present
            }
        }
        _ => ValueState::Present,
    }
}

/// IOD › module › sequence [item] › attribute. The sequences are named by
/// the dictionaries, their items numbered from 1. Without `iod_name` and
/// `module`, where the attribute is not defined, the path starts at the
/// top-level element.
pub fn card_path(
    iod_name: Option<&str>,
    module: Option<&str>,
    file: &DicomFile,
    path: &NodePath,
    dictionaries: &PrivateDictionaries,
) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    if let (Some(iod_name), Some(module)) = (iod_name, module) {
        out.push(iod_name.to_owned());
        out.push(format!("{module} Module"));
    }
    for depth in 0..path.levels.len() {
        // The path to this level's element; its item, if any, is ignored.
        let prefix = NodePath {
            part: path.part,
            levels: path.levels[..=depth].to_vec(),
        };
        let level = path.levels[depth];
        let name = prefix
            .element(file)
            .map(|element| naming(element, dictionaries).name)
            .unwrap_or_else(|| tag_text(level.tag));
        match level.item {
            Some(item) => out.push(format!("{name} [{}]", item + 1)),
            None => out.push(name),
        }
    }
    out
}

/// The card's links for the pinned edition `pin`: the PS3.3 table of
/// `placement`'s module, the PS3.6 entry `entry`, and for a placement,
/// Innolitics at `tags`. Where neither a placement nor a dictionary entry
/// exists, PS3.3 Annex A.
pub fn links(
    pin: &Pin,
    placement: Option<&Placement>,
    entry: Option<&standard::Element>,
    tags: &[u32],
) -> CardLinks {
    let base = edition_base(pin);
    let edition = &pin.edition;
    let ps33 = match (placement, entry) {
        (Some(placement), _) => Some(table_link(pin, &placement.module_table)),
        (None, None) => Some(Link {
            label: format!("PS3.3 {edition} · Annex A"),
            url: format!("{base}output/html/part03.html#chapter_A"),
        }),
        (None, Some(_)) => None,
    };
    let ps36 = entry.map(|entry| Link {
        label: "PS3.6 data dictionary".to_owned(),
        url: format!("{base}output/html/part06.html#{}", entry.xml_id),
    });
    let innolitics = placement.map(|placement| {
        let tags: Vec<String> = tags.iter().map(|tag| format!("{tag:08x}")).collect();
        format!(
            "{INNOLITICS}{}/{}/{}",
            slug(&placement.iod_name),
            slug(&placement.module),
            tags.join("/")
        )
    });
    CardLinks {
        ps33,
        ps36,
        innolitics,
    }
}

/// The link to the PS3.3 table labelled `table`, such as `C.7-5a`, of the
/// pinned edition `pin`: *PS3.3 2026c · Table C.7-5a*.
pub fn table_link(pin: &Pin, table: &str) -> Link {
    Link {
        label: format!("PS3.3 {} · Table {table}", pin.edition),
        url: format!("{}output/html/part03.html#table_{table}", edition_base(pin)),
    }
}

/// The link to the PS3.3 section numbered `section`, such as `C.12.1.1.2`,
/// of the pinned edition `pin`: *PS3.3 2026c · C.12.1.1.2*.
pub fn section_link(pin: &Pin, section: &str) -> Link {
    Link {
        label: format!("PS3.3 {} · {section}", pin.edition),
        url: format!(
            "{}output/html/part03.html#sect_{section}",
            edition_base(pin)
        ),
    }
}

/// The link to the section of PS3.5 numbered `section` of the pinned
/// edition `pin`, where the rules of the VRs are: *PS3.5 2026c · 9.1* for
/// UIDs, *PS3.5 2026c · 6.2.1* for person names, and for `6.2` Table 6.2-1,
/// which holds the rule of each VR: *PS3.5 2026c · 6.2, Table 6.2-1*.
pub fn ps35_link(pin: &Pin, section: &str) -> Link {
    let base = edition_base(pin);
    if section == "6.2" {
        return Link {
            label: format!("PS3.5 {} · 6.2, Table 6.2-1", pin.edition),
            url: format!("{base}output/html/part05.html#table_6.2-1"),
        };
    }
    Link {
        label: format!("PS3.5 {} · {section}", pin.edition),
        url: format!("{base}output/html/part05.html#sect_{section}"),
    }
}

/// The link to the PS3.10 table labelled `table`, such as `7.1-1`, the
/// File Meta Information, of the pinned edition `pin`: *PS3.10 2026c ·
/// Table 7.1-1*.
pub fn ps10_table_link(pin: &Pin, table: &str) -> Link {
    Link {
        label: format!("PS3.10 {} · Table {table}", pin.edition),
        url: format!("{}output/html/part10.html#table_{table}", edition_base(pin)),
    }
}

/// The pinned edition's folder on dicom.nema.org, ending in `/`: see
/// [`Pin::base_url`], which every link to the Standard starts from.
fn edition_base(pin: &Pin) -> String {
    pin.base_url()
}

/// `name` lowercased, with a hyphen for each run of other characters than
/// letters and digits, as Innolitics names IODs and modules: `rt-plan`.
fn slug(name: &str) -> String {
    let mut out = String::new();
    for c in name.chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c.to_ascii_lowercase());
        } else if c != '\'' && !out.is_empty() && !out.ends_with('-') {
            out.push('-');
        }
    }
    out.trim_end_matches('-').to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tags::path::Level;
    use crate::tags::path::tests::{file, sq, text};
    use crate::tags::private_dict::PrivateDictionary;

    const RT_PLAN_STORAGE: &[u8] = b"1.2.840.10008.5.1.4.1.1.481.5\0";

    /// [`file`] as an RT Plan: (0008,0016) RT Plan Storage, then its body.
    /// Beam Sequence › Item 1 › Control Point Sequence › Item 1 holds Gantry
    /// Angle.
    fn plan() -> DicomFile {
        let mut file = file();
        file.body
            .elements
            .insert(1, text(SOP_CLASS_UID, b"UI", RT_PLAN_STORAGE));
        file
    }

    fn beams() -> NodePath {
        NodePath::top(Part::Body, 4, 0x300A_00B0)
    }

    fn gantry() -> NodePath {
        beams()
            .item_at(0)
            .unwrap()
            .element_at(1, 0x300A_0111)
            .unwrap()
            .item_at(0)
            .unwrap()
            .element_at(0, 0x300A_011E)
            .unwrap()
    }

    fn none() -> PrivateDictionaries {
        PrivateDictionaries::new()
    }

    fn gantry_card(definitions: Definitions) -> TagCard {
        card(&plan(), &gantry(), &none(), definitions).unwrap()
    }

    #[test]
    fn the_path_names_the_iod_module_sequences_and_items() {
        let file = plan();
        assert_eq!(
            card_path(Some("RT Plan"), Some("RT Beams"), &file, &gantry(), &none()),
            [
                "RT Plan",
                "RT Beams Module",
                "Beam Sequence [1]",
                "Control Point Sequence [1]",
                "Gantry Angle"
            ]
        );
        // The second beam's item is numbered 2.
        let second = beams()
            .item_at(1)
            .unwrap()
            .element_at(0, 0x300A_00C0)
            .unwrap();
        assert_eq!(
            card_path(None, None, &file, &second, &none()),
            ["Beam Sequence [2]", "Beam Number"]
        );
        assert_eq!(gantry_card(Definitions::bundled()).path.len(), 5);
    }

    #[test]
    fn gantry_angle_in_a_control_point_is_type_1c_with_its_condition() {
        let card = gantry_card(Definitions::bundled());
        assert!(card.defined_here());
        assert_eq!(
            (
                card.name.as_str(),
                card.tag.as_str(),
                card.keyword.as_str(),
                card.vr.as_str(),
                card.vr_name.as_str(),
                card.vm.as_str()
            ),
            (
                "Gantry Angle",
                "(300A,011E)",
                "GantryAngle",
                "DS",
                "Decimal String",
                "1"
            )
        );
        let first = &card.placements[0];
        assert_eq!(
            (
                first.iod_name.as_str(),
                first.module.as_str(),
                first.module_table.as_str(),
                first.attribute_type.as_str()
            ),
            ("RT Plan", "RT Beams", "C.8-50", "1C")
        );
        assert_eq!(card.type_chip().as_deref(), Some("Type 1C here"));
        assert_eq!(card.module_text(), "RT Beams");
        let condition = card.condition_text().unwrap();
        if standard::has_text() {
            assert!(
                condition.starts_with("Required for first Item of Control Point Sequence"),
                "{condition}"
            );
        } else {
            assert_eq!(condition, "PS3.3 C.8.8.14, Table C.8-50");
        }
        assert_eq!(card.state, ValueState::Present);
        assert!(card.terms.is_empty() && card.term_check.is_none());
        assert_eq!(card.edition, standard::EDITION);
        match &card.definition {
            Definition::Text(paragraphs) => assert!(paragraphs[0].starts_with("Gantry angle")),
            other => assert!(!standard::has_text(), "{other:?}"),
        }
    }

    #[test]
    fn the_condition_keeps_the_required_sentences() {
        let paragraphs = vec![
            "The angle, in degrees. Required for first Item, or if it changes.".to_owned(),
            "See Section C.8.8.14.13.".to_owned(),
        ];
        assert_eq!(
            pick_required_if(&paragraphs),
            "Required for first Item, or if it changes."
        );
        let starts = vec![
            "Intro.".to_owned(),
            "Required if X is present. May be present otherwise.".to_owned(),
        ];
        assert_eq!(
            pick_required_if(&starts),
            "Required if X is present. May be present otherwise."
        );
        // No such sentence: the whole text.
        let whole = vec!["Shall be present if X.".to_owned(), " See Y. ".to_owned()];
        assert_eq!(pick_required_if(&whole), "Shall be present if X.\nSee Y.");
        assert_eq!(pick_required_if(&[]), "");
    }

    #[test]
    fn other_types_read_none_with_what_the_type_means() {
        assert_eq!(
            type_note("1"),
            "None. Type 1: must be present with a value."
        );
        assert_eq!(
            type_note("2"),
            "None. Type 2: must be present, may be empty."
        );
        assert_eq!(type_note("3"), "None. Type 3: optional.");
        assert_eq!(type_note(""), "None.");

        // Beam Number in the Beam Sequence is Type 1.
        let number = beams()
            .item_at(0)
            .unwrap()
            .element_at(0, 0x300A_00C0)
            .unwrap();
        let card = card(&plan(), &number, &none(), Definitions::bundled()).unwrap();
        assert_eq!(card.type_chip().as_deref(), Some("Type 1 here"));
        assert_eq!(
            card.condition_text().as_deref(),
            Some("None. Type 1: must be present with a value.")
        );
    }

    #[test]
    fn the_value_is_present_empty_or_missing() {
        let mut file = plan();
        assert_eq!(value_state(&file, &gantry()), ValueState::Present);
        // Zero length, and padding only.
        file.body.elements[2] = text(0x0010_0010, b"PN", b"");
        file.body.elements[3] = text(0x0010_0010, b"PN", b"  ");
        let name = |index| NodePath::top(Part::Body, index, 0x0010_0010);
        assert_eq!(value_state(&file, &name(2)), ValueState::Empty);
        assert_eq!(value_state(&file, &name(3)), ValueState::Empty);
        // A sequence with no items.
        file.body.elements.push(sq(0x300A_0070, vec![]));
        let empty = NodePath::top(Part::Body, 5, 0x300A_0070);
        assert_eq!(value_state(&file, &empty), ValueState::Empty);
        // Binary zeros are a value.
        file.body.elements.push(text(0x0028_0010, b"US", &[0, 0]));
        let rows = NodePath::top(Part::Body, 6, 0x0028_0010);
        assert_eq!(value_state(&file, &rows), ValueState::Present);
        // A path that no longer resolves.
        let stale = NodePath::top(Part::Body, 9, 0x300A_011E);
        assert_eq!(value_state(&file, &stale), ValueState::Missing);
        assert_eq!(ValueState::Missing.text(), "Missing");
        assert!(ValueState::Empty.warns() && !ValueState::Present.warns());
    }

    fn term(value: &str, kind: ValueKind, position: u32) -> Term {
        Term {
            value: value.to_owned(),
            kind,
            position,
        }
    }

    fn strings(values: &[&str]) -> Vec<String> {
        values.iter().map(|v| (*v).to_owned()).collect()
    }

    #[test]
    fn the_values_are_checked_against_the_terms() {
        let beam_type = [
            term("STATIC", ValueKind::Enumerated, 0),
            term("DYNAMIC", ValueKind::Enumerated, 0),
        ];
        let ok = term_check(&strings(&["STATIC"]), &beam_type).unwrap();
        assert_eq!(ok.text(), "STATIC is an enumerated value");
        assert!(!ok.breaks_enumeration());
        let bad = term_check(&strings(&["FOO"]), &beam_type).unwrap();
        assert_eq!(bad.text(), "FOO is not an enumerated value");
        assert!(bad.breaks_enumeration());

        // Several values, each checked.
        let both = term_check(&strings(&["STATIC", "FOO"]), &beam_type).unwrap();
        assert_eq!(
            both.text(),
            "STATIC is an enumerated value; FOO is not an enumerated value"
        );

        // A list for Value 1 only, as Image Type's first value.
        let image_type = [
            term("ORIGINAL", ValueKind::Enumerated, 1),
            term("DERIVED", ValueKind::Enumerated, 1),
            term("PRIMARY", ValueKind::Enumerated, 2),
        ];
        let check = term_check(&strings(&["ORIGINAL", "PRIMARY", "AXIAL"]), &image_type).unwrap();
        assert_eq!(
            check.text(),
            "ORIGINAL is an enumerated value; PRIMARY is an enumerated value"
        );
        let check = term_check(&strings(&["DERIVED", "ORIGINAL"]), &image_type).unwrap();
        assert!(check.breaks_enumeration());

        // A term written in hexadecimal matches the number a binary value
        // reads as.
        let pixel_representation = [
            term("0000H", ValueKind::Enumerated, 0),
            term("0001H", ValueKind::Enumerated, 0),
        ];
        let check = term_check(&strings(&["1"]), &pixel_representation).unwrap();
        assert!(!check.breaks_enumeration());
        let check = term_check(&strings(&["2"]), &pixel_representation).unwrap();
        assert!(check.breaks_enumeration());
        assert!(!term_matches("BOTH", "11"));

        // Defined terms only.
        let defined = [term("CW", ValueKind::Defined, 0)];
        let check = term_check(&strings(&["XX"]), &defined).unwrap();
        assert_eq!(check.text(), "XX is not a listed defined term");
        assert!(!check.breaks_enumeration());
        assert_eq!(
            term_check(&strings(&["CW"]), &defined).unwrap().text(),
            "CW is a listed defined term"
        );

        // No terms, or nothing to check.
        assert_eq!(term_check(&strings(&["STATIC"]), &[]), None);
        assert_eq!(term_check(&strings(&[""]), &beam_type), None);
    }

    #[test]
    fn the_terms_are_listed_by_kind() {
        let terms = [
            term("CW", ValueKind::Enumerated, 0),
            term("CC", ValueKind::Enumerated, 0),
            term("NONE", ValueKind::Enumerated, 0),
        ];
        assert_eq!(
            terms_lines(&terms),
            [("Enumerated values:".to_owned(), "CW, CC, NONE".to_owned())]
        );
        let mixed = [
            term("ORIGINAL", ValueKind::Enumerated, 1),
            term("PRIMARY", ValueKind::Enumerated, 2),
            term("AXIAL", ValueKind::Defined, 3),
        ];
        assert_eq!(
            terms_lines(&mixed),
            [
                (
                    "Enumerated values:".to_owned(),
                    "Value 1: ORIGINAL; Value 2: PRIMARY".to_owned()
                ),
                ("Defined terms:".to_owned(), "Value 3: AXIAL".to_owned())
            ]
        );
        assert!(terms_lines(&[]).is_empty());
    }

    #[test]
    fn beam_type_lists_its_enumerated_values_and_checks_the_file() {
        let mut file = plan();
        let beam = beams().item_at(0).unwrap();
        let Value::Sequence(sequence) = &mut file.body.elements[4].value else {
            panic!("the beam sequence");
        };
        sequence.items[0]
            .data_set
            .elements
            .push(text(0x300A_00C4, b"CS", b"STATIC"));
        let beam_type = beam.element_at(2, 0x300A_00C4).unwrap();
        let card = card(&file, &beam_type, &none(), Definitions::bundled()).unwrap();
        let values: Vec<_> = card.terms.iter().map(|t| t.value.as_str()).collect();
        assert_eq!(values, ["STATIC", "DYNAMIC"]);
        assert!(card.terms.iter().all(|t| t.kind == ValueKind::Enumerated));
        assert_eq!(
            card.in_this_file(),
            "Present: STATIC is an enumerated value"
        );
        assert!(!card.state_warns());
    }

    #[test]
    fn the_links_go_to_the_pinned_edition() {
        let pin = standard::pin();
        let card = gantry_card(Definitions::bundled());
        let ps33 = card.links.ps33.clone().unwrap();
        assert_eq!(ps33.label, format!("PS3.3 {} · Table C.8-50", pin.edition));
        assert_eq!(
            ps33.url,
            format!(
                "https://dicom.nema.org/medical/dicom/{}/output/html/part03.html#table_C.8-50",
                pin.edition
            )
        );
        let entry = standard::element(0x300A_011E).unwrap();
        let ps36 = card.links.ps36.clone().unwrap();
        assert_eq!(ps36.label, "PS3.6 data dictionary");
        assert_eq!(
            ps36.url,
            format!(
                "https://dicom.nema.org/medical/dicom/{}/output/html/part06.html#{}",
                pin.edition, entry.xml_id
            )
        );
        assert_eq!(
            card.links.innolitics.as_deref(),
            Some("https://dicom.innolitics.com/ciods/rt-plan/rt-beams/300a00b0/300a0111/300a011e")
        );
        assert_eq!(card.links.urls().len(), 3);

        // Not defined here: the PS3.6 entry only.
        let only = links(pin, None, Some(entry), &[0x300A_011E]);
        assert!(only.ps33.is_none() && only.innolitics.is_none());
        assert_eq!(only.ps36, Some(ps36));
        // No dictionary entry either: PS3.3 Annex A.
        let annex = links(pin, None, None, &[0x0029_1001]);
        assert!(annex.ps33.unwrap().url.ends_with("part03.html#chapter_A"));
        assert!(annex.ps36.is_none());
    }

    #[test]
    fn a_pin_with_another_source_links_by_edition() {
        let mut pin = standard::pin().clone();
        pin.source = "file:///somewhere/else/".to_owned();
        assert_eq!(
            edition_base(&pin),
            format!("https://dicom.nema.org/medical/dicom/{}/", pin.edition)
        );
        assert_eq!(slug("Patient's Name"), "patients-name");
        assert_eq!(slug("RT Ion Plan"), "rt-ion-plan");
    }

    /// The table Gantry Angle is defined in, on the bundled edition's
    /// PS3.3 page.
    fn rt_beams_url() -> String {
        format!(
            "https://dicom.nema.org/medical/dicom/{}/output/html/part03.html#table_C.8-50",
            standard::pin().edition
        )
    }

    // @unit: without the Standard's text, the definition is the citation
    // of where the Standard defines the attribute, with a link to it.
    #[test]
    fn without_the_text_the_definition_cites_the_standard_with_a_link() {
        let card = gantry_card(Definitions::not_bundled());
        let Definition::Cited(citation) = &card.definition else {
            panic!("{:?}", card.definition);
        };
        assert_eq!(
            (
                citation.part.as_str(),
                citation.section.as_str(),
                citation.table.as_str()
            ),
            ("PS3.3", "C.8.8.14", "C.8-50")
        );
        assert_eq!(card.definition_text(), "PS3.3 C.8.8.14, Table C.8-50");
        assert_eq!(
            card.definition_link(),
            Some(Link {
                label: "PS3.3 C.8.8.14, Table C.8-50".into(),
                url: rt_beams_url(),
            })
        );
        assert!(card.urls().contains(&rt_beams_url()));
        assert!(!Definitions::not_bundled().is_bundled());
        // The rest is as with it.
        let full = gantry_card(Definitions::bundled());
        assert_eq!(card.path, full.path);
        assert_eq!(card.links, full.links);
        let shape = |card: &TagCard| -> Vec<(String, String, String)> {
            card.placements
                .iter()
                .map(|p| {
                    (
                        p.iod_name.clone(),
                        p.module.clone(),
                        p.attribute_type.clone(),
                    )
                })
                .collect()
        };
        assert_eq!(shape(&card), shape(&full));
        assert_eq!(
            (
                card.vr_name.as_str(),
                card.vm.as_str(),
                card.edition.as_str()
            ),
            ("Decimal String", "1", standard::EDITION)
        );
    }

    // @unit: without the Standard's text, a 1C or 2C attribute's condition
    // is the citation of where the Standard states it, with a link to it.
    #[test]
    fn without_the_text_the_condition_cites_the_standard_with_a_link() {
        let gantry = gantry_card(Definitions::not_bundled());
        let ConditionText::Cited(citation) = &gantry.placements[0].condition else {
            panic!("{:?}", gantry.placements[0].condition);
        };
        assert_eq!(citation.text(), "PS3.3 C.8.8.14, Table C.8-50");
        assert_eq!(
            gantry.condition_text().as_deref(),
            Some("PS3.3 C.8.8.14, Table C.8-50")
        );
        assert_eq!(
            gantry.condition_link().map(|link| link.url),
            Some(rt_beams_url())
        );
        // A macro's attribute is cited by the macro's table, wherever it is
        // included: Universal Entity ID Type in the Patient Module.
        let located = standard::locate("A.20.3-1", &[0x0010_0024, 0x0040_0033]);
        let cited = located
            .first()
            .map(|(_, location)| condition_for(location, Definitions::not_bundled()));
        assert_eq!(
            cited,
            Some(ConditionText::Cited(standard::table_citation("10-18")))
        );
        // A Type that is not 1C or 2C needs no citation.
        let number = beams()
            .item_at(0)
            .unwrap()
            .element_at(0, 0x300A_00C0)
            .unwrap();
        let number_card = card(&plan(), &number, &none(), Definitions::not_bundled()).unwrap();
        assert_eq!(number_card.condition_link(), None);
        assert_eq!(
            number_card.condition_text().as_deref(),
            Some("None. Type 1: must be present with a value.")
        );
    }

    /// With the Standard's text, the card shows the definition and the
    /// condition as the Standard words them, and cites nothing in their
    /// place.
    #[cfg(feature = "standard-text")]
    #[test]
    fn with_the_text_the_card_shows_the_definition_and_the_condition() {
        let card = gantry_card(Definitions::bundled());
        let Definition::Text(paragraphs) = &card.definition else {
            panic!("{:?}", card.definition);
        };
        assert!(paragraphs[0].starts_with("Gantry angle of radiation source"));
        assert_eq!(card.definition_text(), paragraphs.join("\n"));
        assert_eq!(card.definition_link(), None);
        let ConditionText::Text(condition) = &card.placements[0].condition else {
            panic!("{:?}", card.placements[0].condition);
        };
        assert!(condition.starts_with("Required for first Item of Control Point Sequence"));
        assert_eq!(card.condition_link(), None);
        assert_eq!(card.urls().len(), 3, "the card's own links only");
    }

    fn not_defined(file: &DicomFile, path: &NodePath) -> TagCard {
        let card = card(file, path, &none(), Definitions::bundled()).unwrap();
        assert!(!card.defined_here(), "{}", card.tag);
        assert!(card.placements.is_empty() && card.type_chip().is_none());
        assert_eq!(card.condition_text(), None);
        assert_eq!(card.module_text(), "");
        assert!(card.links.innolitics.is_none());
        card
    }

    #[test]
    fn what_the_standard_does_not_define_here_still_has_a_card() {
        let mut file = plan();
        // File Meta Information.
        let meta = not_defined(&file, &NodePath::top(Part::Meta, 0, 0x0002_0010));
        assert_eq!(
            (meta.name.as_str(), meta.vr.as_str(), meta.vm.as_str()),
            ("Transfer Syntax UID", "UI", "1")
        );
        assert_eq!(meta.not_defined, Some(NotDefined::FileMeta));
        assert!(meta.links.ps36.is_some());

        // An attribute that is not in the RT Plan IOD: Specific Character
        // Set is, so use Pixel Spacing.
        file.body.elements.push(text(0x0028_0030, b"DS", b"1\\1 "));
        let spacing = not_defined(&file, &NodePath::top(Part::Body, 5, 0x0028_0030));
        assert_eq!(
            spacing.not_defined.as_ref().unwrap().note(),
            "Not defined in the RT Plan IOD at this location."
        );
        assert_eq!(spacing.path, ["Pixel Spacing"]);
        assert_eq!((spacing.vr.as_str(), spacing.vm.as_str()), ("DS", "2"));

        // A private element, named by a private dictionary.
        let mut private = text(0x0029_1001, b"LO", b"PELVIS");
        private.private_creator = Some("ACME RT 1.0".to_owned());
        file.body
            .elements
            .push(text(0x0029_0010, b"LO", b"ACME RT 1.0 "));
        file.body.elements.push(private);
        let path = NodePath::top(Part::Body, 7, 0x0029_1001);
        let mut dictionaries = PrivateDictionaries::new();
        dictionaries.add(
            PrivateDictionary::parse(
                b"creator,tag,vr,vm,name,keyword\nACME RT 1.0,\"0029,xx01\",LO,1,Acme Site Name,AcmeSiteName\n",
            )
            .unwrap(),
        );
        let card = card(&file, &path, &dictionaries, Definitions::bundled()).unwrap();
        assert_eq!(
            (card.name.as_str(), card.keyword.as_str(), card.vr.as_str()),
            ("Acme Site Name", "AcmeSiteName", "LO")
        );
        assert_eq!(card.private_creator.as_deref(), Some("ACME RT 1.0"));
        assert_eq!(
            card.not_defined.unwrap().note(),
            "Private element of ACME RT 1.0; not defined by the DICOM Standard."
        );
        assert!(card.links.ps33.unwrap().label.ends_with("Annex A"));

        // An unknown SOP Class.
        file.body.elements[1] = text(SOP_CLASS_UID, b"UI", b"1.2.3.4\0");
        let unknown = not_defined(&file, &gantry());
        assert_eq!(unknown.not_defined, Some(NotDefined::UnknownSopClass));
        assert_eq!(unknown.name, "Gantry Angle");
        assert_eq!(unknown.path[0], "Beam Sequence [1]");
    }

    /// The corpus plan without `removed` at its top level, in a workspace,
    /// and the check of it.
    fn checked_plan(removed: u32) -> (crate::Workspace, crate::Results) {
        use crate::open::{LoadBatch, Loaded};
        let corpus = test_corpus::generate(test_corpus::DEFAULT_SEED);
        let bytes = &corpus
            .files
            .iter()
            .find(|f| f.name == "good/rtplan.dcm")
            .unwrap()
            .bytes;
        let mut file =
            sigiledit_dicom::parse_bytes(bytes, sigiledit_dicom::LoadMode::HeaderFirst).unwrap();
        file.body.elements.retain(|e| e.tag != removed);
        let mut workspace = crate::Workspace::new();
        workspace.add(LoadBatch {
            loaded: vec![Loaded {
                location: crate::Location::Disk("/data/rtplan.dcm".into()),
                file,
                bytes: None,
                stamp: None,
            }],
            skipped: Vec::new(),
            root: "/data".into(),
            dicomdirs: Vec::new(),
        });
        let results = crate::check(&workspace, &crate::CheckOptions::default());
        (workspace, results)
    }

    // @req-13.2 @unit: the *Compliance* line names each rule broken, or
    // reads *No issues under DICOM 2026c*.
    #[test]
    fn the_compliance_line_names_the_rule_or_says_there_is_no_issue() {
        let card = gantry_card(Definitions::bundled());
        assert_eq!(card.compliance, None);
        assert_eq!(card.compliance_lines(), [NOT_CHECKED_YET]);
        assert!(!card.compliance_warns());
        let clean = card.clone().with_findings(&[]);
        assert_eq!(
            clean.compliance_lines(),
            [format!("No issues under DICOM {}", standard::EDITION)]
        );
        assert_eq!(clean.compliance_lines(), ["No issues under DICOM 2026c"]);
        assert!(!clean.compliance_warns());

        // A finding: its rule and source, in `warn`.
        let (_, results) = checked_plan(0x0008_0090);
        let (_, finding) = results.findings().next().unwrap();
        let warned = card.with_findings(&[finding]);
        assert_eq!(
            warned.compliance_lines(),
            std::slice::from_ref(&finding.message)
        );
        // What is wrong first, the source last.
        let line = &warned.compliance_lines()[0];
        assert!(
            line.starts_with("Referring Physician's Name is missing. "),
            "{line}"
        );
        assert!(line.contains(" DICOM PS3.3 2026c · Table "), "{line}");
        assert!(warned.compliance_warns());
        let entry = &warned.compliance.as_ref().unwrap()[0];
        assert_eq!(entry.label, "Missing");
        assert!(entry.citation.starts_with("PS3.3 2026c · Table "));
    }

    // @req-13.1 @req-13.2 @unit: a profile rule the element breaks is named
    // with its IHE-RO source; with profiles selected, the no-issue line
    // names them after the DICOM edition.
    #[test]
    fn the_compliance_line_names_a_profile_rule_and_the_profiles_checked() {
        let card = gantry_card(Definitions::bundled());
        let clean = card
            .clone()
            .with_findings(&[])
            .with_profiles(vec!["BRTO-II", "TPPC"]);
        assert_eq!(
            clean.compliance_lines(),
            ["No issues under DICOM 2026c, BRTO-II, TPPC"]
        );
        assert_eq!(
            card.clone().with_profiles(vec!["TPPC"]).compliance_lines(),
            [NOT_CHECKED_YET]
        );

        // A plan without RT Plan Label (300A,0002), checked under TPPC.
        let (workspace, _) = checked_plan(0x300A_0002);
        let options = crate::CheckOptions::with_profiles([standard::Profile::Tppc]);
        let results = crate::check(&workspace, &options);
        let finding = results
            .findings()
            .map(|(_, finding)| finding)
            .find(|finding| finding.rule.as_str() == "TPPC:038")
            .expect("the TPPC finding");
        let warned = card
            .with_findings(&[finding])
            .with_profiles(options.profile_ids());
        assert!(warned.compliance_warns());
        let line = &warned.compliance_lines()[0];
        assert!(line.starts_with("Not met: "), "{line}");
        assert!(line.contains(". IHE-RO TPPC · RO TF-3 § "), "{line}");
        assert!(line.contains("RT Plan Label"), "{line}");
        let entry = &warned.compliance.as_ref().unwrap()[0];
        assert_eq!(entry.label, "Profile rule");
        assert!(
            entry.citation.starts_with("IHE-RO TPPC · RO TF-3 § "),
            "{}",
            entry.citation
        );
    }

    // @req-8.1 @req-13.2 @unit: a missing attribute's card names the
    // attribute and its module, and reads *Missing*.
    #[test]
    fn a_missing_attribute_has_a_card_naming_it_and_its_module() {
        let (workspace, results) = checked_plan(0x0008_0060);
        let open = workspace.get(crate::FileId(0)).unwrap();
        let missing = results.missing_in(open.id);
        let crate::Place::Missing { target, tag } = &missing[0].place else {
            panic!("a missing place");
        };
        let card = missing_card(&open.file, target, *tag, Definitions::bundled())
            .unwrap()
            .with_findings(&missing);
        assert_eq!(
            (card.name.as_str(), card.tag.as_str(), card.vr.as_str()),
            ("Modality", "(0008,0060)", "CS")
        );
        assert_eq!(card.state, ValueState::Missing);
        assert_eq!(card.in_this_file(), "Missing");
        assert!(card.state_warns());
        assert_eq!(card.type_chip().as_deref(), Some("Type 1 here"));
        assert_eq!(card.path, ["RT Plan", "RT Series Module", "Modality"]);
        let line = &card.compliance_lines()[0];
        assert!(line.contains("Modality"), "{line}");
        assert!(line.contains("RT Series Module"), "{line}");
        assert!(card.links.ps33.is_some());
        // A tag the dictionary does not know has no card.
        assert!(missing_card(&open.file, target, 0x0009_1001, Definitions::bundled()).is_none());
    }

    #[test]
    fn an_item_or_a_stale_path_has_no_card() {
        let file = plan();
        assert!(
            card(
                &file,
                &beams().item_at(0).unwrap(),
                &none(),
                Definitions::bundled()
            )
            .is_none()
        );
        let stale = NodePath {
            part: Part::Body,
            levels: vec![Level {
                element: 0,
                tag: 0x300A_00B0,
                item: None,
            }],
        };
        assert!(card(&file, &stale, &none(), Definitions::bundled()).is_none());
    }
}
