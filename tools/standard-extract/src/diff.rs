// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The edition diff: what changed in `elements`, `modules` and `deid`
//! between two editions, and which hand-coded rules cite text that changed.
//! It compares dataset files only, so it runs offline, with no DocBook XML.
//! Nothing here reads or writes files; `standard-extract diff` does.
//!
//! - Rows are matched by their key: `elements` by tag, `modules` by table
//!   and path of tags (`#n` for a repeat, `include:` for an include), and
//!   `deid` by tag as written. A row is changed when any field other than
//!   `edition` and `xml_id` differs; those two say where a row came from,
//!   not what it says.
//! - A rule is matched to its source in the new edition by the `xml:id` it
//!   cited, and listed if the text there changed. If that `xml:id` is gone,
//!   it is matched by the rule itself (a new `sources` row that lists the
//!   same rule: the same VR, term, attribute row or IOD, module and path),
//!   then by the cited row's table and location, and listed in any case.
//!   If that `xml:id` is still there but no longer lists the rule, and
//!   another row does, the rule moved: it is listed with that row, whether
//!   or not the old row's text changed.

use std::collections::BTreeMap;
use std::fmt::Write as _;

use serde::Serialize;
use serde_json::Value;
use sigiledit_standard::schema::{Row, edition_diff_heading};
use sigiledit_standard::{Dataset, SourceText};

/// The fields that do not count as a change of a row.
pub const IGNORED_FIELDS: [&str; 2] = ["edition", "xml_id"];

/// One field of a row that differs between editions.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FieldChange {
    /// The field's name as stored, such as `vm`.
    pub field: String,
    /// Its value in the old edition, or `null` if the row lacked it.
    pub old: Value,
    /// Its value in the new edition, or `null` if the row lacks it.
    pub new: Value,
}

/// A row in both editions whose content differs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChangedRow {
    /// The row's key.
    pub key: String,
    /// The fields that differ, in the order of their names.
    pub fields: Vec<FieldChange>,
}

/// What changed in one dataset between two editions, each list sorted by
/// key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RowDiff {
    /// The number of rows in the old edition.
    pub old_rows: usize,
    /// The number of rows in the new edition.
    pub new_rows: usize,
    /// The rows only the new edition has, with their content.
    pub added: Vec<(String, Value)>,
    /// The rows only the old edition has, with their content.
    pub removed: Vec<(String, Value)>,
    /// The rows in both whose content differs.
    pub changed: Vec<ChangedRow>,
}

/// A row as a JSON object, without the fields that are not compared.
fn content<R: Serialize>(row: &R) -> Result<BTreeMap<String, Value>, String> {
    match serde_json::to_value(row).map_err(|e| e.to_string())? {
        Value::Object(map) => Ok(map
            .into_iter()
            .filter(|(field, _)| !IGNORED_FIELDS.contains(&field.as_str()))
            .collect()),
        other => Err(format!("a row is not an object: {other}")),
    }
}

/// Each row of `dataset` by its key, as a JSON object without the fields
/// that are not compared.
fn by_key<R: Row + Serialize>(
    dataset: &Dataset<R>,
) -> Result<BTreeMap<String, BTreeMap<String, Value>>, String> {
    let mut rows = BTreeMap::new();
    for row in &dataset.rows {
        if rows.insert(row.key(), content(row)?).is_some() {
            return Err(format!(
                "{}: the key {} appears more than once",
                dataset.dataset,
                row.key()
            ));
        }
    }
    Ok(rows)
}

/// The rows added, removed and changed from `old` to `new`, matched by
/// their key. See the module.
pub fn diff_rows<R: Row + Serialize>(
    old: &Dataset<R>,
    new: &Dataset<R>,
) -> Result<RowDiff, String> {
    let old_rows = by_key(old)?;
    let mut new_rows = by_key(new)?;
    let mut diff = RowDiff {
        old_rows: old.rows.len(),
        new_rows: new.rows.len(),
        added: Vec::new(),
        removed: Vec::new(),
        changed: Vec::new(),
    };
    for (key, before) in old_rows {
        let Some(after) = new_rows.remove(&key) else {
            diff.removed
                .push((key, Value::Object(before.into_iter().collect())));
            continue;
        };
        let mut fields: Vec<&String> = before.keys().chain(after.keys()).collect();
        fields.sort();
        fields.dedup();
        let changes: Vec<FieldChange> = fields
            .into_iter()
            .filter_map(|field| {
                let old = before.get(field).cloned().unwrap_or(Value::Null);
                let new = after.get(field).cloned().unwrap_or(Value::Null);
                (old != new).then(|| FieldChange {
                    field: field.clone(),
                    old,
                    new,
                })
            })
            .collect();
        if !changes.is_empty() {
            diff.changed.push(ChangedRow {
                key,
                fields: changes,
            });
        }
    }
    diff.added = new_rows
        .into_iter()
        .map(|(key, row)| (key, Value::Object(row.into_iter().collect())))
        .collect();
    Ok(diff)
}

/// How a rule's source was found in the new edition.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Found {
    /// At the `xml:id` the rule cited, whose text changed.
    SameXmlId,
    /// The cited `xml:id` is gone; a new row lists the same rule.
    SameRule,
    /// The cited `xml:id` is gone; a new row is at the same table and
    /// location.
    SameLocation,
    /// The cited `xml:id` is gone, and nothing matches.
    Nothing,
    /// The cited `xml:id` is still there, but the rule now cites another
    /// one, which a new row lists.
    Moved,
}

/// A hand-coded rule whose source changed: its text differs, or its
/// `xml:id` no longer exists. It holds where the text is, not the text: the
/// report cites the Standard and quotes nothing from it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuleChange {
    /// The rule as `file:key`, such as `vr:DS`.
    pub rule: String,
    /// The part it cites.
    pub part: String,
    /// The `xml:id` it cites in the old edition.
    pub old_xml_id: String,
    /// The `xml:id` of the matching text in the new edition, if any.
    pub new_xml_id: Option<String>,
    /// How the new text was found.
    pub found: Found,
}

/// Every rule of `old`'s `sources` whose source text changed in `new`, or
/// whose `xml:id` `new` lacks, sorted by rule. See the module for how a rule
/// is matched.
pub fn diff_sources(old: &Dataset<SourceText>, new: &Dataset<SourceText>) -> Vec<RuleChange> {
    let by_key: BTreeMap<String, &SourceText> = new.rows.iter().map(|r| (r.key(), r)).collect();
    let mut by_rule: BTreeMap<&str, &SourceText> = BTreeMap::new();
    let mut by_location: BTreeMap<(&str, &str), &SourceText> = BTreeMap::new();
    for row in &new.rows {
        for rule in &row.rules {
            by_rule.entry(rule).or_insert(row);
        }
        by_location
            .entry((&row.table, &row.location))
            .or_insert(row);
    }
    let mut changes = Vec::new();
    for source in &old.rows {
        let kept = by_key.get(&source.key()).copied();
        for rule in &source.rules {
            let elsewhere = by_rule
                .get(rule.as_str())
                .copied()
                .filter(|row| row.key() != source.key());
            let (matched, found) = if let Some(row) = kept {
                if !row.rules.contains(rule)
                    && let Some(moved) = elsewhere
                {
                    (Some(moved), Found::Moved)
                } else if row.text == source.text {
                    continue;
                } else {
                    (Some(row), Found::SameXmlId)
                }
            } else if let Some(row) = elsewhere {
                (Some(row), Found::SameRule)
            } else if let Some(row) = by_location.get(&(&source.table, &source.location)) {
                (Some(*row), Found::SameLocation)
            } else {
                (None, Found::Nothing)
            };
            changes.push(RuleChange {
                rule: rule.clone(),
                part: source.part.clone(),
                old_xml_id: source.xml_id.clone(),
                new_xml_id: matched.map(|r| r.xml_id.clone()),
                found,
            });
        }
    }
    changes.sort_by(|a, b| a.rule.cmp(&b.rule).then(a.old_xml_id.cmp(&b.old_xml_id)));
    changes
}

/// What changed in one dataset, under its name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Section {
    /// The dataset's name, such as `elements`.
    pub dataset: String,
    /// What changed in it.
    pub diff: RowDiff,
}

/// `text` as Markdown inline code, fenced so a backtick in it cannot end it.
fn code(text: &str) -> String {
    if text.contains('`') {
        format!("`` {text} ``")
    } else {
        format!("`{text}`")
    }
}

/// A JSON value as compact JSON in inline code.
fn json(value: &Value) -> String {
    code(&value.to_string())
}

/// The edition diff report, in Markdown: the heading of
/// [`edition_diff_heading`], then each section's counts and its added,
/// removed and changed rows, then the rules to re-review, each with a link
/// to the text it cites in each edition. It quotes no text from the
/// Standard, so it is kept in the data folder, which the public repository
/// has. With no `old` edition, it says there is none to compare with and
/// lists nothing.
pub fn report(
    old_edition: Option<&str>,
    new_edition: &str,
    sections: &[Section],
    rules: &[RuleChange],
) -> String {
    let mut out = edition_diff_heading(old_edition, new_edition);
    out.push_str("\n\n");
    let Some(old_edition) = old_edition else {
        let _ = writeln!(
            out,
            "Edition {new_edition} is the first edition pinned, so there is no earlier \
             edition to compare it with: no rows of `elements`, `modules` or `deid` and no \
             hand-coded rules are listed.\n\n\
             Written by `standard-extract diff --first`. When the pin moves to a new edition, \
             `standard-extract diff` writes this file again, comparing the new edition's \
             datasets with these. See `README.md`."
        );
        return out;
    };
    let _ = writeln!(
        out,
        "Written by `standard-extract diff` from the dataset files of editions {old_edition} \
         and {new_edition}. Rows of `elements` are matched by tag, of `modules` by table and \
         path of tags, and of `deid` by tag as written; a row is changed when a field other \
         than `edition` and `xml_id` differs. This report is informational: nothing in it \
         fails the build. The rules under \"Hand-coded rules to re-review\" are re-reviewed in \
         the pull request that changes the pin, each against the text it cites in each \
         edition, linked on dicom.nema.org: this report quotes none of it. See `README.md`."
    );
    for Section { dataset, diff } in sections {
        let _ = writeln!(
            out,
            "\n## {dataset}\n\n{old_edition}: {} rows. {new_edition}: {} rows. {} added, {} \
             removed, {} changed.",
            diff.old_rows,
            diff.new_rows,
            diff.added.len(),
            diff.removed.len(),
            diff.changed.len()
        );
        for (heading, rows) in [("Added", &diff.added), ("Removed", &diff.removed)] {
            if rows.is_empty() {
                continue;
            }
            let _ = writeln!(out, "\n### {heading}\n");
            for (key, row) in rows {
                let _ = writeln!(out, "- {}: {}", code(key), json(row));
            }
        }
        if !diff.changed.is_empty() {
            out.push_str("\n### Changed\n\n");
            for row in &diff.changed {
                let _ = writeln!(out, "- {}", code(&row.key));
                for change in &row.fields {
                    let _ = writeln!(
                        out,
                        "  - {}: {} → {}",
                        code(&change.field),
                        json(&change.old),
                        json(&change.new)
                    );
                }
            }
        }
    }
    let _ = writeln!(
        out,
        "\n## Hand-coded rules to re-review\n\n{} rules cite text that changed or an `xml:id` \
         that no longer exists.",
        rules.len()
    );
    if !rules.is_empty() {
        out.push('\n');
    }
    for change in rules {
        let what = match change.found {
            Found::SameXmlId => "source text changed".to_owned(),
            Found::SameRule => "`xml:id` no longer exists; found by the rule".to_owned(),
            Found::SameLocation => {
                "`xml:id` no longer exists; found by its table and location".to_owned()
            }
            Found::Nothing => "`xml:id` no longer exists; nothing matches".to_owned(),
            Found::Moved => "the rule now cites another `xml:id`".to_owned(),
        };
        let new_id = change
            .new_xml_id
            .as_deref()
            .map_or_else(|| "none".to_owned(), code);
        let _ = writeln!(
            out,
            "- {}: {what}\n  - {} `xml:id`: {} → {new_id}",
            code(&change.rule),
            change.part,
            code(&change.old_xml_id)
        );
        for (edition, xml_id) in [
            (old_edition, Some(change.old_xml_id.as_str())),
            (new_edition, change.new_xml_id.as_deref()),
        ] {
            let at = xml_id.map_or_else(|| "none".to_owned(), |id| link(edition, &change.part, id));
            let _ = writeln!(out, "  - {edition}: {at}");
        }
    }
    out
}

/// Where `xml_id` is in `part` of `edition` on dicom.nema.org, as a
/// Markdown link, such as
/// `<https://dicom.nema.org/medical/dicom/2026c/output/html/part03.html#para_…>`;
/// the HTML pages keep the DocBook `xml:id`s as anchors. The `xml:id` in
/// inline code for a part not written `PS3.n`.
fn link(edition: &str, part: &str, xml_id: &str) -> String {
    match part
        .strip_prefix("PS3.")
        .and_then(|n| n.parse::<u32>().ok())
    {
        Some(n) => format!(
            "<https://dicom.nema.org/medical/dicom/{edition}/output/html/part{n:02}.html#{xml_id}>"
        ),
        None => code(xml_id),
    }
}

#[cfg(test)]
mod tests {
    use sigiledit_standard::schema::edition_diff_new_edition;
    use sigiledit_standard::{DeidRow, Element, ModuleAttribute, ModuleRowKind};

    use super::*;

    fn dataset<R>(name: &str, edition: &str, tables: &[&str], rows: Vec<R>) -> Dataset<R> {
        Dataset {
            dataset: name.into(),
            edition: edition.into(),
            part: "PS3.x".into(),
            tables: tables.iter().map(|t| t.to_string()).collect(),
            rows,
        }
    }

    fn element(tag: &str, name: &str, vm: &str, edition: &str) -> Element {
        Element {
            tag: tag.into(),
            keyword: name.replace(' ', ""),
            name: name.into(),
            vr: vec!["DS".into()],
            vm: vm.into(),
            retired: false,
            note: String::new(),
            edition: edition.into(),
            table: "6-1".into(),
            xml_id: format!("para_{edition}_{}", &tag[1..5]),
        }
    }

    fn elements(edition: &str, rows: &[(&str, &str, &str)]) -> Dataset<Element> {
        dataset(
            "elements",
            edition,
            &["6-1"],
            rows.iter()
                .map(|(tag, name, vm)| element(tag, name, vm, edition))
                .collect(),
        )
    }

    fn change(field: &str, old: Value, new: Value) -> FieldChange {
        FieldChange {
            field: field.into(),
            old,
            new,
        }
    }

    #[test]
    fn elements_are_added_removed_and_changed_by_tag() {
        let old = elements(
            "2026c",
            &[
                ("(300A,011E)", "Gantry Angle", "1"),
                ("(0010,0010)", "Patient's Name", "1"),
                ("(0008,0001)", "Length to End", "1"),
            ],
        );
        // Every row has a new edition and xml:id; only the content counts.
        let new = elements(
            "2027a",
            &[
                ("(0010,0010)", "Patient's Name", "1"),
                ("(300A,011E)", "Gantry Angle", "1-2"),
                ("(0018,9999)", "New Thing", "1"),
            ],
        );
        let diff = diff_rows(&old, &new).unwrap();
        assert_eq!((diff.old_rows, diff.new_rows), (3, 3));
        let added: Vec<&str> = diff.added.iter().map(|(k, _)| k.as_str()).collect();
        assert_eq!(added, ["(0018,9999)"]);
        assert_eq!(diff.added[0].1["name"], "New Thing");
        assert_eq!(diff.added[0].1.get("edition"), None);
        let removed: Vec<&str> = diff.removed.iter().map(|(k, _)| k.as_str()).collect();
        assert_eq!(removed, ["(0008,0001)"]);
        assert_eq!(
            diff.changed,
            [ChangedRow {
                key: "(300A,011E)".into(),
                fields: vec![change("vm", "1".into(), "1-2".into())],
            }]
        );
    }

    fn module_row(path: &[&str], tag: &str, kind: &str, occurrence: u32) -> ModuleAttribute {
        ModuleAttribute {
            kind: ModuleRowKind::Attribute,
            depth: path.len() as u32,
            path: path.iter().map(|t| t.to_string()).collect(),
            tag: tag.into(),
            name: format!("Attribute {tag}"),
            attribute_type: kind.into(),
            include: String::new(),
            cid: String::new(),
            occurrence,
            edition: "2026c".into(),
            table: "C.8-50".into(),
            xml_id: format!("para_{occurrence}"),
        }
    }

    #[test]
    fn module_rows_are_matched_by_table_and_path_with_their_repeats() {
        let beam = ["(300A,00B0)"];
        let old = dataset(
            "modules",
            "2026c",
            &["C.8-50"],
            vec![
                module_row(&beam, "(300A,011E)", "1C", 1),
                module_row(&beam, "(300A,011E)", "3", 2),
                module_row(&beam, "(300A,0120)", "1C", 1),
            ],
        );
        let mut gantry = module_row(&beam, "(300A,011E)", "1C", 1);
        gantry.edition = "2027a".into();
        gantry.xml_id = "para_moved".into();
        let mut new = dataset(
            "modules",
            "2027a",
            &["C.8-50"],
            vec![
                gantry,
                module_row(&beam, "(300A,011E)", "2C", 2),
                module_row(&beam, "(300A,0122)", "1C", 1),
            ],
        );
        for row in &mut new.rows {
            row.edition = "2027a".into();
        }
        let diff = diff_rows(&old, &new).unwrap();
        assert_eq!(diff.added[0].0, "C.8-50|(300A,00B0)/(300A,0122)");
        assert_eq!(diff.removed[0].0, "C.8-50|(300A,00B0)/(300A,0120)");
        assert_eq!(
            diff.changed,
            [ChangedRow {
                key: "C.8-50|(300A,00B0)/(300A,011E)#2".into(),
                fields: vec![change("type", "3".into(), "2C".into())],
            }],
            "the first Gantry Angle differs only in edition and xml_id"
        );
    }

    fn deid_row(tag: &str, basic: &str, retain_uids: &str, edition: &str) -> DeidRow {
        DeidRow {
            name: format!("Attribute {tag}"),
            tag: tag.into(),
            retired: "N".into(),
            in_std_comp_iod: "Y".into(),
            basic: basic.into(),
            retain_safe_private: String::new(),
            retain_uids: retain_uids.into(),
            retain_device_identity: String::new(),
            retain_institution_identity: String::new(),
            retain_patient_characteristics: String::new(),
            retain_longitudinal_full_dates: String::new(),
            retain_longitudinal_modified_dates: String::new(),
            clean_descriptors: String::new(),
            clean_structured_content: String::new(),
            clean_graphics: String::new(),
            edition: edition.into(),
            table: "E.1-1".into(),
            xml_id: format!("para_{edition}"),
        }
    }

    #[test]
    fn deid_rows_are_matched_by_tag_as_written() {
        let old = dataset(
            "deid",
            "2026c",
            &["E.1-1"],
            vec![
                deid_row("(0020,000D)", "U", "K", "2026c"),
                deid_row("(60xx,3000)", "X", "", "2026c"),
                deid_row("(0010,0010)", "Z", "", "2026c"),
            ],
        );
        let new = dataset(
            "deid",
            "2027a",
            &["E.1-1"],
            vec![
                deid_row("(0020,000D)", "U", "", "2027a"),
                deid_row("(50xx,xxxx)", "X", "", "2027a"),
                deid_row("(0010,0010)", "Z", "", "2027a"),
            ],
        );
        let diff = diff_rows(&old, &new).unwrap();
        assert_eq!(diff.added[0].0, "(50xx,xxxx)");
        assert_eq!(diff.removed[0].0, "(60xx,3000)");
        assert_eq!(
            diff.changed,
            [ChangedRow {
                key: "(0020,000D)".into(),
                fields: vec![change("retain_uids", "K".into(), "".into())],
            }]
        );
    }

    fn source(xml_id: &str, location: &str, text: &str, rules: &[&str]) -> SourceText {
        SourceText {
            part: "PS3.3".into(),
            xml_id: xml_id.into(),
            table: "C.8-50".into(),
            location: location.into(),
            text: vec![text.into()],
            rules: rules.iter().map(|r| r.to_string()).collect(),
            edition: "2026c".into(),
        }
    }

    const GANTRY: &str = "C.8-50|(300A,00B0)/(300A,0111)/(300A,011E)";
    const TABLE_TOP: &str = "C.8-50|(300A,00B0)/(300A,0111)/(300A,0128)";
    const COUCH: &str = "C.8-50|(300A,00B0)/(300A,0111)/(300A,0122)";
    const PITCH: &str = "C.8-50|(300A,00B0)/(300A,0111)/(300A,0140)";

    fn sources(edition: &str, rows: Vec<SourceText>) -> Dataset<SourceText> {
        let mut dataset = dataset("sources", edition, &["C.8-50"], rows);
        for row in &mut dataset.rows {
            row.edition = edition.into();
        }
        dataset
    }

    /// The old edition's sources, and a new edition in which Gantry Angle's
    /// text changed, Table Top's `xml:id` changed but the rule was re-cited,
    /// Couch Angle's `xml:id` changed and its rule was not, Pitch's row is
    /// gone, and the unchanged rule is unchanged.
    fn two_editions() -> (Dataset<SourceText>, Dataset<SourceText>) {
        let gantry = format!("conditions:{GANTRY}");
        let table_top = format!("conditions:{TABLE_TOP}");
        let couch = format!("conditions:{COUCH}");
        let pitch = format!("conditions:{PITCH}");
        let old = sources(
            "2026c",
            vec![
                source("para_gantry", GANTRY, "Gantry | Required if A.", &[&gantry]),
                source(
                    "para_top",
                    TABLE_TOP,
                    "Table Top | Required if B.",
                    &[&table_top],
                ),
                source("para_couch", COUCH, "Couch | Required if C.", &[&couch]),
                source("para_pitch", PITCH, "Pitch | Required if D.", &[&pitch]),
                source(
                    "para_same",
                    "C.8-50|(300A,00B0)",
                    "Beam | Same.",
                    &["references:A.20.3-1|C.8-50|(300A,00B0)"],
                ),
            ],
        );
        let new = sources(
            "2027a",
            vec![
                source(
                    "para_gantry",
                    GANTRY,
                    "Gantry | Required if A or E.",
                    &[&gantry],
                ),
                source(
                    "para_top_2",
                    TABLE_TOP,
                    "Table Top | Required if B.",
                    &[&table_top],
                ),
                source(
                    "para_couch_2",
                    COUCH,
                    "Couch | Required if C2.",
                    &["conditions:C.8-50|other"],
                ),
                source(
                    "para_same",
                    "C.8-50|(300A,00B0)",
                    "Beam | Same.",
                    &["references:A.20.3-1|C.8-50|(300A,00B0)"],
                ),
            ],
        );
        (old, new)
    }

    #[test]
    fn rules_are_matched_by_xml_id_then_by_rule_then_by_location() {
        let (old, new) = two_editions();
        let changes = diff_sources(&old, &new);
        let summary: Vec<(&str, Found, Option<&str>)> = changes
            .iter()
            .map(|c| (c.rule.as_str(), c.found, c.new_xml_id.as_deref()))
            .collect();
        let gantry = format!("conditions:{GANTRY}");
        let table_top = format!("conditions:{TABLE_TOP}");
        let couch = format!("conditions:{COUCH}");
        let pitch = format!("conditions:{PITCH}");
        assert_eq!(
            summary,
            [
                (gantry.as_str(), Found::SameXmlId, Some("para_gantry")),
                (couch.as_str(), Found::SameLocation, Some("para_couch_2")),
                (table_top.as_str(), Found::SameRule, Some("para_top_2")),
                (pitch.as_str(), Found::Nothing, None),
            ],
            "sorted by rule; the unchanged rule is not listed"
        );
        assert_eq!(changes[0].old_xml_id, "para_gantry");
        assert_eq!(changes[3].old_xml_id, "para_pitch");
    }

    #[test]
    fn a_rule_moved_off_an_unchanged_source_still_cited_by_another_is_listed() {
        let kept = "conditions:C.8-50|kept";
        let moved = "conditions:C.8-50|moved";
        let old = sources(
            "2026c",
            vec![source("para_x", "C.8-50|x", "Same.", &[kept, moved])],
        );
        let new = sources(
            "2027a",
            vec![
                source("para_x", "C.8-50|x", "Same.", &[kept]),
                source("para_y", "C.8-50|y", "Moved here.", &[moved]),
            ],
        );
        let changes = diff_sources(&old, &new);
        assert_eq!(changes.len(), 1, "the rule still at para_x is unchanged");
        let change = &changes[0];
        assert_eq!(change.rule, moved);
        assert_eq!(change.found, Found::Moved);
        assert_eq!(change.old_xml_id, "para_x");
        assert_eq!(change.new_xml_id.as_deref(), Some("para_y"));

        // When the old row's text changed too, the moved rule is listed with
        // its new row, and the rule left behind with the changed text.
        let new = sources(
            "2027a",
            vec![
                source("para_x", "C.8-50|x", "Changed.", &[kept]),
                source("para_y", "C.8-50|y", "Moved here.", &[moved]),
            ],
        );
        let summary: Vec<(String, Found, Option<String>)> = diff_sources(&old, &new)
            .into_iter()
            .map(|c| (c.rule, c.found, c.new_xml_id))
            .collect();
        assert_eq!(
            summary,
            [
                (kept.to_owned(), Found::SameXmlId, Some("para_x".to_owned())),
                (moved.to_owned(), Found::Moved, Some("para_y".to_owned())),
            ]
        );
    }

    #[test]
    fn each_rule_citing_a_changed_source_is_listed() {
        let rules = ["references:A|C.8-50|x", "references:B|C.8-50|x"];
        let old = sources("2026c", vec![source("para_x", "C.8-50|x", "Old.", &rules)]);
        let new = sources("2027a", vec![source("para_x", "C.8-50|x", "New.", &rules)]);
        let listed: Vec<String> = diff_sources(&old, &new)
            .into_iter()
            .map(|c| c.rule)
            .collect();
        assert_eq!(listed, rules);
    }

    #[test]
    fn the_report_names_both_editions_and_lists_every_change_in_order() {
        let old = elements(
            "2026c",
            &[
                ("(300A,011E)", "Gantry Angle", "1"),
                ("(0008,0001)", "Length to End", "1"),
            ],
        );
        let new = elements(
            "2027a",
            &[
                ("(300A,011E)", "Gantry Angle", "1-2"),
                ("(0018,9999)", "New Thing", "1"),
                ("(0018,0001)", "Newer Thing", "1"),
            ],
        );
        let (old_sources, new_sources) = two_editions();
        let text = report(
            Some("2026c"),
            "2027a",
            &[Section {
                dataset: "elements".into(),
                diff: diff_rows(&old, &new).unwrap(),
            }],
            &diff_sources(&old_sources, &new_sources),
        );
        let first = text.lines().next().unwrap();
        assert_eq!(first, "# Edition diff: 2026c to 2027a");
        assert_eq!(edition_diff_new_edition(first), Some("2027a"));
        for expected in [
            "## elements\n\n2026c: 2 rows. 2027a: 3 rows. 2 added, 1 removed, 1 changed.",
            "### Added\n\n- `(0018,0001)`: `{",
            "### Removed\n\n- `(0008,0001)`: `{",
            "### Changed\n\n- `(300A,011E)`\n  - `vm`: `\"1\"` → `\"1-2\"`\n",
            "## Hand-coded rules to re-review\n\n4 rules",
            "- `conditions:C.8-50|(300A,00B0)/(300A,0111)/(300A,011E)`: source text changed\n  \
             - PS3.3 `xml:id`: `para_gantry` → `para_gantry`\n  \
             - 2026c: <https://dicom.nema.org/medical/dicom/2026c/output/html/part03.html#para_gantry>\n  \
             - 2027a: <https://dicom.nema.org/medical/dicom/2027a/output/html/part03.html#para_gantry>\n",
            "`xml:id` no longer exists; nothing matches\n  - PS3.3 `xml:id`: `para_pitch` → none\n  \
             - 2026c: <https://dicom.nema.org/medical/dicom/2026c/output/html/part03.html#para_pitch>\n  \
             - 2027a: none\n",
        ] {
            assert!(text.contains(expected), "{expected:?} not in:\n{text}");
        }
        // It cites the text of each rule and quotes none of it: the report
        // is kept in the data folder, which the public repository has.
        for source in old_sources.rows.iter().chain(&new_sources.rows) {
            for quoted in &source.text {
                assert!(!text.contains(quoted.as_str()), "{quoted:?} in:\n{text}");
            }
        }
        // Added rows are sorted by key.
        let added = text.find("(0018,0001)").unwrap();
        assert!(added < text.find("(0018,9999)").unwrap());
        // Every row's content is shown without its edition or xml:id.
        assert!(!text.contains("para_2027a"), "{text}");
        // The same input gives the same report.
        assert_eq!(
            text,
            report(
                Some("2026c"),
                "2027a",
                &[Section {
                    dataset: "elements".into(),
                    diff: diff_rows(&old, &new).unwrap(),
                }],
                &diff_sources(&old_sources, &new_sources),
            )
        );
    }

    #[test]
    fn with_no_earlier_edition_the_report_says_so_and_lists_nothing() {
        let text = report(None, "2026c", &[], &[]);
        let first = text.lines().next().unwrap();
        assert_eq!(first, "# Edition diff: 2026c, no earlier edition");
        assert_eq!(edition_diff_new_edition(first), Some("2026c"));
        assert!(text.contains("no earlier edition to compare it with"));
        assert!(!text.contains("## "), "no sections: {text}");
    }

    #[test]
    fn a_cited_xml_id_links_to_its_part_in_that_edition() {
        assert_eq!(
            link("2027a", "PS3.5", "para_x"),
            "<https://dicom.nema.org/medical/dicom/2027a/output/html/part05.html#para_x>"
        );
        assert_eq!(
            link("2026c", "PS3.16", "sect_CID_7"),
            "<https://dicom.nema.org/medical/dicom/2026c/output/html/part16.html#sect_CID_7>"
        );
        assert_eq!(link("2026c", "IHE-RO TF", "para_x"), "`para_x`");
    }

    #[test]
    fn code_spans_survive_backticks() {
        assert_eq!(code("a"), "`a`");
        assert_eq!(code("a`b"), "`` a`b ``");
    }
}
