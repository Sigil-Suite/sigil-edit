// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! `standard-extract`: builds SigilEdit's bundled DICOM Standard datasets
//! from the pinned edition's DocBook XML: the structured data in the data
//! folder, and the text quoted from the Standard in the text folder beside
//! it. See `crates/sigiledit-standard/data/README.md`.

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use roxmltree::{Document, ParsingOptions};
use sigiledit_standard::schema::{CONDITION_IODS, EDITION_DIFF_FILE, IHE_RO_PART, REFERENCE_IODS};
use sigiledit_standard::{
    Dataset, DeidRow, Element, Iod, ModuleAttribute, Pin, QuotedText, SourceText, Uid,
};
use standard_extract::diff::{Section, diff_rows, diff_sources, report as diff_report};
use standard_extract::docbook::Index;
use standard_extract::rules::Rules;
use standard_extract::{
    Difference, MODALITY_OVERRIDES, PARTS, RT_IODS, Status, candidate_statuses, charset_rules,
    check_elements, check_rules, check_uids, compact, condition_rules, context_groups_dataset,
    cross_check_attributes, cross_check_sop_classes, dataset_json, deid_dataset,
    descriptions_dataset, elements_dataset, iods_dataset, make_pin, modules_dataset, pin_json,
    pinned_part, proposed_target, read, reference_candidates, reference_counts, reference_coverage,
    reference_exclusion_rules, reference_rules, rt_cids, sections_dataset, sop_classes_dataset,
    sources_dataset, uids_dataset, values_dataset, verify_edition, verify_part, vr_rules,
    worklist_dataset,
};

const USAGE: &str = "\
Usage:
  standard-extract pin <docbook-dir> <edition>   record the edition and a SHA-256 of each part
  standard-extract extract <docbook-dir>         check the hand-coded rules' citations and
                                                 write the datasets from the pinned parts, and
                                                 the text they quote to the text folder; a
                                                 file of hand-kept text missing there is
                                                 written with no rows, and one there is kept
  standard-extract check <attributes.json> <sops.json>
                                                 cross-check elements and uids with Innolitics
  standard-extract candidates                    list the reference map's candidates from the
                                                 data files, each mapped, excluded or new,
                                                 and what the map lacks; writes nothing
  standard-extract diff <old-data-dir> <new-data-dir>
                                                 compare the datasets of two editions, offline,
                                                 and write edition-diff.md to <new-data-dir>;
                                                 it reads each folder's text folder, and
                                                 cites the text that changed, quoting none
  standard-extract diff --first <data-dir>       write edition-diff.md to <data-dir> for the
                                                 first edition pinned, with nothing to compare

<docbook-dir> holds the edition's DocBook folder as published, with
part03/part03.xml, part04/part04.xml, part05/part05.xml,
part06/part06.xml, part15/part15.xml and part16/part16.xml. Add --data <dir> to use a data
folder other than crates/sigiledit-standard/data. A data folder's text folder is the folder
`text` beside it, as crates/sigiledit-standard/text is beside crates/sigiledit-standard/data.";

fn main() -> ExitCode {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    let data = match take_option(&mut args, "--data") {
        Ok(dir) => dir.map(PathBuf::from).unwrap_or_else(default_data_dir),
        Err(e) => return fail(&e),
    };
    let result = match args
        .iter()
        .map(String::as_str)
        .collect::<Vec<_>>()
        .as_slice()
    {
        ["pin", source, edition] => pin(Path::new(source), edition, &data),
        ["extract", source] => extract(Path::new(source), &data),
        ["check", attributes, sops] => check(Path::new(attributes), Path::new(sops), &data),
        ["candidates"] => candidates(&data),
        ["diff", ..] => match diff_command(&args) {
            Some(command) => diff(&command),
            None => Err(USAGE.to_owned()),
        },
        _ => Err(USAGE.to_owned()),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => fail(&e),
    }
}

fn fail(message: &str) -> ExitCode {
    eprintln!("{message}");
    ExitCode::FAILURE
}

/// Removes `--name <value>` from `args` and gives the value.
fn take_option(args: &mut Vec<String>, name: &str) -> Result<Option<String>, String> {
    let Some(at) = args.iter().position(|a| a == name) else {
        return Ok(None);
    };
    if at + 1 >= args.len() {
        return Err(format!("{name} needs a value"));
    }
    let value = args.remove(at + 1);
    args.remove(at);
    Ok(Some(value))
}

/// What `diff` compares.
#[derive(Debug, PartialEq, Eq)]
enum DiffCommand {
    /// The first edition pinned, in this data folder: nothing to compare.
    First(PathBuf),
    /// The data folders of the old and the new edition.
    Between(PathBuf, PathBuf),
}

/// The `diff` command `args` give, if they are one.
fn diff_command(args: &[String]) -> Option<DiffCommand> {
    match args
        .iter()
        .map(String::as_str)
        .collect::<Vec<_>>()
        .as_slice()
    {
        ["diff", "--first", data] => Some(DiffCommand::First(PathBuf::from(data))),
        ["diff", old, new] if !old.starts_with("--") && !new.starts_with("--") => {
            Some(DiffCommand::Between(PathBuf::from(old), PathBuf::from(new)))
        }
        _ => None,
    }
}

/// The files of the text folder that `extract` writes from the XML on every
/// run: the descriptions, the IOD modules' conditions and the sources.
const EXTRACTED_TEXT: [&str; 3] = ["descriptions.json", "iod_conditions.json", "sources.json"];

/// The files of the text folder kept by hand, with the dataset and part each
/// holds: the condition rules' sentences, picked by hand from the
/// descriptions, and the IHE-RO requirements, copied by hand from the IHE-RO
/// PDFs. Neither can be written from the XML. `extract` writes each with no
/// rows where it is missing, so a tree without the text folder builds with
/// `standard-text` (the IHE-RO rules then show their summaries and
/// citations), and never changes one that is there.
const HAND_KEPT_TEXT: [(&str, &str, &str); 2] = [
    ("rule_conditions.json", "rule_conditions", "PS3.3"),
    ("ihe_ro.json", "ihe_ro", IHE_RO_PART),
];

/// A file of quoted text with no rows, as `extract` writes a missing
/// [`HAND_KEPT_TEXT`] file.
fn no_text(dataset: &str, edition: &str, part: &str) -> Dataset<QuotedText> {
    Dataset {
        dataset: dataset.to_owned(),
        edition: edition.to_owned(),
        part: part.to_owned(),
        tables: Vec::new(),
        rows: Vec::new(),
    }
}

/// Writes `contents` to `path` only if no file is there, and says which.
/// A file that is there is left exactly as it is.
fn write_if_missing(path: &Path, contents: &str) -> Result<(), String> {
    use std::io::Write;
    let created = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path);
    match created {
        Ok(mut file) => {
            file.write_all(contents.as_bytes())
                .map_err(|e| format!("cannot write {}: {e}", path.display()))?;
            println!("wrote {}, with no rows", path.display());
            Ok(())
        }
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
            println!("kept {}, which is kept by hand", path.display());
            Ok(())
        }
        Err(e) => Err(format!("cannot write {}: {e}", path.display())),
    }
}

fn default_data_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../crates/sigiledit-standard/data")
}

/// The text folder of the data folder `data`: the folder `text` beside it,
/// which holds the text quoted from the Standard. It is left out of the
/// public repository, so `extract` creates it when it is missing.
fn text_dir(data: &Path) -> PathBuf {
    data.parent().unwrap_or(Path::new("")).join("text")
}

fn parse(xml: &[u8]) -> Result<Document<'_>, String> {
    let text = std::str::from_utf8(xml).map_err(|e| format!("the XML is not UTF-8: {e}"))?;
    let options = ParsingOptions {
        allow_dtd: true,
        ..ParsingOptions::default()
    };
    Document::parse_with_options(text, options).map_err(|e| format!("the XML does not parse: {e}"))
}

fn write(path: &Path, contents: &str) -> Result<(), String> {
    std::fs::write(path, contents).map_err(|e| format!("cannot write {}: {e}", path.display()))?;
    println!("wrote {}", path.display());
    Ok(())
}

fn read_pin(data: &Path) -> Result<Pin, String> {
    let path = data.join("edition.json");
    let text = String::from_utf8(read(&path)?).map_err(|e| e.to_string())?;
    let pin: Pin = serde_json::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))?;
    let violations = pin.violations();
    if violations.is_empty() {
        Ok(pin)
    } else {
        Err(format!("{}: {}", path.display(), violations.join("; ")))
    }
}

fn pin(source: &Path, edition: &str, data: &Path) -> Result<(), String> {
    let mut parts = Vec::new();
    for (part, path) in PARTS {
        let xml = read(&source.join(path))?;
        verify_edition(&parse(&xml)?, edition).map_err(|e| format!("{path}: {e}"))?;
        parts.push((part, path, xml));
    }
    let borrowed: Vec<(&str, &str, &[u8])> = parts
        .iter()
        .map(|(p, path, xml)| (*p, *path, xml.as_slice()))
        .collect();
    let pin = make_pin(edition, &borrowed);
    let violations = pin.violations();
    if !violations.is_empty() {
        return Err(violations.join("; "));
    }
    write(&data.join("edition.json"), &pin_json(&pin)?)
}

fn extract(source: &Path, data: &Path) -> Result<(), String> {
    let pin = read_pin(data)?;
    let mut parts = Vec::new();
    for (part, _) in PARTS {
        let pinned = pinned_part(&pin, part)?;
        let xml = read(&source.join(&pinned.path))?;
        verify_part(&pin, pinned, &xml)?;
        parts.push(xml);
    }
    // Each part is parsed once and kept for the whole run.
    let mut docs = Vec::new();
    for ((part, _), xml) in PARTS.iter().zip(&parts) {
        let doc = parse(xml).map_err(|e| format!("{part}: {e}"))?;
        verify_edition(&doc, &pin.edition).map_err(|e| format!("{part}: {e}"))?;
        docs.push(doc);
    }
    let [ps3_3, ps3_4, ps3_5, ps3_6, ps3_15, ps3_16] = docs.as_slice() else {
        return Err("the extractor reads PS3.3, PS3.4, PS3.5, PS3.6, PS3.15 and PS3.16".to_owned());
    };
    let ps3_3 = Index::new(ps3_3);
    let ps3_4 = Index::new(ps3_4);
    let ps3_5 = Index::new(ps3_5);
    let ps3_15 = Index::new(ps3_15);
    let ps3_16 = Index::new(ps3_16);
    let edition = &pin.edition;

    // The hand-coded rules are not written here; their citations must match
    // the pinned parts before anything is.
    let (vr, charsets, conditions, references, exclusions) = (
        vr_rules()?,
        charset_rules()?,
        condition_rules()?,
        reference_rules()?,
        reference_exclusion_rules()?,
    );
    let rules = Rules {
        vr: &vr,
        charsets: &charsets,
        conditions: &conditions,
        references: &references,
        exclusions: &exclusions,
    };
    println!("{}", check_rules(&ps3_3, &ps3_5, edition, &rules)?);

    let elements = elements_dataset(ps3_6, edition)?;
    let uids = uids_dataset(ps3_6, edition)?;
    let (iods, iod_conditions) = iods_dataset(&ps3_3, edition)?;
    let roots: Vec<String> = iods.rows.iter().map(|r| r.module_table.clone()).collect();
    let (modules, module_notes) = modules_dataset(&ps3_3, edition, &roots)?;
    let cited: Vec<String> = modules.tables.iter().chain(&iods.tables).cloned().collect();
    let sections = sections_dataset(&ps3_3, edition, &cited)?;
    let (values, value_notes) = values_dataset(&ps3_3, edition, &modules)?;
    let (sop_classes, sop_class_notes) = sop_classes_dataset(
        &ps3_4,
        &ps3_3,
        edition,
        &iods,
        &modules,
        &values,
        &uids.rows,
        MODALITY_OVERRIDES,
    )?;
    let deid = deid_dataset(&ps3_15, edition)?;
    let (descriptions, description_notes) = descriptions_dataset(&ps3_3, edition, &modules)?;
    let (worklist, worklist_counts) =
        worklist_dataset(edition, &iods, &modules, &descriptions, &CONDITION_IODS)?;
    let rt = rt_cids(&ps3_3, &iods, &modules, &RT_IODS)?;
    let (context_groups, context_group_notes) = context_groups_dataset(&ps3_16, edition, &rt)?;
    let sources = sources_dataset(&ps3_3, &ps3_5, edition, &rules, &modules)?;
    for note in module_notes
        .iter()
        .chain(&value_notes)
        .chain(&sop_class_notes)
        .chain(&description_notes)
        .chain(&context_group_notes)
    {
        println!("note: {note}");
    }

    // Nothing is written until every dataset has passed its schema. The
    // structured data goes to the data folder, the text quoted from the
    // Standard to the text folder.
    let text = text_dir(data);
    std::fs::create_dir_all(&text).map_err(|e| format!("cannot create {}: {e}", text.display()))?;
    write(&data.join("elements.json"), &dataset_json(&elements)?)?;
    write(&data.join("uids.json"), &dataset_json(&uids)?)?;
    write(&data.join("iods.json"), &dataset_json(&iods)?)?;
    write(&data.join("modules.json"), &dataset_json(&modules)?)?;
    write(&data.join("sections.json"), &dataset_json(&sections)?)?;
    write(&data.join("values.json"), &dataset_json(&values)?)?;
    write(&data.join("sop_classes.json"), &dataset_json(&sop_classes)?)?;
    write(&data.join("deid.json"), &dataset_json(&deid)?)?;
    write(
        &data.join("context_groups.json"),
        &dataset_json(&context_groups)?,
    )?;
    write(&data.join("worklist_1c2c.json"), &dataset_json(&worklist)?)?;
    let [descriptions_file, iod_conditions_file, sources_file] = EXTRACTED_TEXT;
    write(&text.join(descriptions_file), &dataset_json(&descriptions)?)?;
    write(
        &text.join(iod_conditions_file),
        &dataset_json(&iod_conditions)?,
    )?;
    write(&text.join(sources_file), &dataset_json(&sources)?)?;
    for (file, dataset, part) in HAND_KEPT_TEXT {
        write_if_missing(
            &text.join(file),
            &dataset_json(&no_text(dataset, edition, part))?,
        )?;
    }
    println!(
        "edition {edition}: {} elements, {} uids, {} iods rows ({} with a condition), {} \
         modules rows in {} tables, {} tables with their section, {} values, {} sop_classes, {} deid, {} \
         descriptions, {} context_groups rows in {} groups ({} referenced by the RT IODs), {} \
         sources cited by the rules",
        elements.rows.len(),
        uids.rows.len(),
        iods.rows.len(),
        iod_conditions.rows.len(),
        modules.rows.len(),
        modules.tables.len(),
        sections.rows.len(),
        values.rows.len(),
        sop_classes.rows.len(),
        deid.rows.len(),
        descriptions.rows.len(),
        context_groups.rows.len(),
        context_groups.tables.len(),
        rt.len(),
        sources.rows.len()
    );
    println!(
        "worklist_1c2c: {} rows of 1C and 2C attributes",
        worklist.rows.len()
    );
    for name in CONDITION_IODS {
        println!("  {name}: {}", worklist_counts.get(name).unwrap_or(&0));
    }
    Ok(())
}

fn read_text(path: &Path) -> Result<String, String> {
    String::from_utf8(read(path)?).map_err(|e| format!("{}: {e}", path.display()))
}

/// Prints a list under a heading, if it has anything in it.
fn report(heading: &str, items: &[String]) {
    if !items.is_empty() {
        println!("  {heading} ({}): {}", items.len(), items.join(", "));
    }
}

fn differences(list: &[Difference]) -> Vec<String> {
    list.iter()
        .map(|(tag, ours, theirs)| format!("{tag} {ours:?} vs {theirs:?}"))
        .collect()
}

fn check(attributes: &Path, sops: &Path, data: &Path) -> Result<(), String> {
    let elements: Dataset<Element> = read_dataset(&data.join("elements.json"))?;
    let uids: Dataset<Uid> = read_dataset(&data.join("uids.json"))?;
    let attributes = cross_check_attributes(&read_text(attributes)?)
        .map_err(|e| format!("{}: {e}", attributes.display()))?;
    let sop_classes = cross_check_sop_classes(&read_text(sops)?)
        .map_err(|e| format!("{}: {e}", sops.display()))?;

    let elements_check = check_elements(&elements.rows, &attributes);
    println!(
        "elements: {} rows, Innolitics {} attributes",
        elements_check.ours, elements_check.theirs
    );
    report("missing from elements", &elements_check.missing);
    report(
        "VM differs (elements vs Innolitics)",
        &differences(&elements_check.vm_differs),
    );
    report(
        "keyword differs, expected where renamed (elements vs Innolitics)",
        &differences(&elements_check.keyword_differs),
    );
    report(
        "only in elements, expected for newer attributes",
        &elements_check.extra,
    );

    let uids_check = check_uids(&uids.rows, &sop_classes);
    println!(
        "uids: {} SOP classes, Innolitics {}",
        uids_check.ours, uids_check.theirs
    );
    report("missing from uids", &uids_check.missing);
    report("in uids but not as a SOP class", &uids_check.not_sop_class);

    let mut failures = Vec::new();
    if !elements_check.passes() {
        failures.push("an Innolitics attribute is missing from elements or has another VM");
    }
    if !uids_check.passes() {
        failures.push("an Innolitics SOP class is missing from uids or is not a SOP class there");
    }
    if failures.is_empty() {
        Ok(())
    } else {
        Err(failures.join("; "))
    }
}

/// Lists the reference map's candidates in the data files: each as `mapped`,
/// `excluded` or `new`, a draft row of the map for each new one, and every
/// gap between the candidates and the map. Fails if there is a gap.
fn candidates(data: &Path) -> Result<(), String> {
    let iods: Dataset<Iod> = read_dataset(&data.join("iods.json"))?;
    let modules: Dataset<ModuleAttribute> = read_dataset(&data.join("modules.json"))?;
    let elements: Dataset<Element> = read_dataset(&data.join("elements.json"))?;
    let references = reference_rules()?;
    let exclusions = reference_exclusion_rules()?;
    let candidates = reference_candidates(&iods, &modules, &elements, &REFERENCE_IODS)?;
    let statuses = candidate_statuses(&candidates, &references, &exclusions);
    let mut drafts = Vec::new();
    for (candidate, status) in candidates.iter().zip(&statuses) {
        let word = match status {
            Status::Mapped => "mapped",
            Status::Excluded => "excluded",
            Status::New => "new",
        };
        println!("{word:8} {} {}", candidate.key(), candidate.name);
        if *status == Status::New {
            let line = match proposed_target(candidate) {
                Some(target) => compact(&candidate.draft(target))?,
                None => format!(
                    "{} (no target proposed: map it by hand or exclude it)",
                    compact(&candidate.exclusion("Reason."))?
                ),
            };
            drafts.push(line);
        }
    }
    println!(
        "{} candidates in {} IODs: {} mapped, {} excluded, {} new",
        candidates.len(),
        REFERENCE_IODS.len(),
        statuses.iter().filter(|s| **s == Status::Mapped).count(),
        statuses.iter().filter(|s| **s == Status::Excluded).count(),
        drafts.len()
    );
    for ((name, target), count) in reference_counts(&references.rows) {
        println!("  {name}, {}: {count}", compact(&target)?.trim_matches('"'));
    }
    if !drafts.is_empty() {
        println!("draft rows of the new candidates, to check against PS3.3:");
        for line in &drafts {
            println!("    {line},");
        }
    }
    let gaps = reference_coverage(&candidates, &references, &exclusions);
    if gaps.is_empty() {
        Ok(())
    } else {
        Err(format!(
            "the reference map does not cover the candidates:\n  {}",
            gaps.join("\n  ")
        ))
    }
}

/// A data folder's pinned edition and the datasets the diff compares.
struct DiffData {
    edition: String,
    elements: Dataset<Element>,
    modules: Dataset<ModuleAttribute>,
    deid: Dataset<DeidRow>,
    sources: Dataset<SourceText>,
}

/// Reads a data folder's pin and the datasets the diff compares, each of
/// which must be of the pinned edition: `sources.json` from its text folder,
/// the others from the data folder.
fn read_diff_data(data: &Path) -> Result<DiffData, String> {
    let edition = read_pin(data)?.edition;
    let read = |path: &Path, found: &str| {
        if found == edition {
            Ok(())
        } else {
            Err(format!(
                "{}: edition {found}, but {} pins {edition}",
                path.display(),
                data.join("edition.json").display()
            ))
        }
    };
    let path = data.join("elements.json");
    let elements: Dataset<Element> = read_dataset(&path)?;
    read(&path, &elements.edition)?;
    let path = data.join("modules.json");
    let modules: Dataset<ModuleAttribute> = read_dataset(&path)?;
    read(&path, &modules.edition)?;
    let path = data.join("deid.json");
    let deid: Dataset<DeidRow> = read_dataset(&path)?;
    read(&path, &deid.edition)?;
    let path = text_dir(data).join("sources.json");
    let sources: Dataset<SourceText> = read_dataset(&path)?;
    read(&path, &sources.edition)?;
    Ok(DiffData {
        edition,
        elements,
        modules,
        deid,
        sources,
    })
}

/// Writes the edition diff report: from two data folders, offline, or for
/// the first edition pinned. See `standard_extract::diff`.
fn diff(command: &DiffCommand) -> Result<(), String> {
    let (target, text) = match command {
        DiffCommand::First(data) => {
            let pin = read_pin(data)?;
            (data, diff_report(None, &pin.edition, &[], &[]))
        }
        DiffCommand::Between(old_dir, new_dir) => {
            let old = read_diff_data(old_dir)?;
            let new = read_diff_data(new_dir)?;
            if old.edition == new.edition {
                return Err(format!(
                    "both folders are edition {}: diff compares two editions",
                    new.edition
                ));
            }
            let sections = vec![
                Section {
                    dataset: "elements".to_owned(),
                    diff: diff_rows(&old.elements, &new.elements)?,
                },
                Section {
                    dataset: "modules".to_owned(),
                    diff: diff_rows(&old.modules, &new.modules)?,
                },
                Section {
                    dataset: "deid".to_owned(),
                    diff: diff_rows(&old.deid, &new.deid)?,
                },
            ];
            let rules = diff_sources(&old.sources, &new.sources);
            for Section { dataset, diff } in &sections {
                println!(
                    "{dataset}: {} added, {} removed, {} changed",
                    diff.added.len(),
                    diff.removed.len(),
                    diff.changed.len()
                );
            }
            println!("{} hand-coded rules to re-review", rules.len());
            (
                new_dir,
                diff_report(Some(&old.edition), &new.edition, &sections, &rules),
            )
        }
    };
    // The report cites the source text that changed and quotes none of it,
    // so it is kept with the datasets, where the public repository has it.
    write(&target.join(EDITION_DIFF_FILE), &text)
}

fn read_dataset<R: serde::de::DeserializeOwned + sigiledit_standard::schema::Row>(
    path: &Path,
) -> Result<Dataset<R>, String> {
    let text = String::from_utf8(read(path)?).map_err(|e| e.to_string())?;
    let dataset: Dataset<R> =
        serde_json::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))?;
    let violations = dataset.violations();
    if violations.is_empty() {
        Ok(dataset)
    } else {
        Err(format!("{}: {}", path.display(), violations.join("; ")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    fn args(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn an_option_is_taken_out_of_the_arguments() {
        let mut list = args(&["extract", "--data", "out", "src"]);
        assert_eq!(take_option(&mut list, "--data"), Ok(Some("out".into())));
        assert_eq!(list, args(&["extract", "src"]));
    }

    #[test]
    fn a_missing_option_is_none_and_one_without_a_value_is_an_error() {
        let mut list = args(&["extract", "src"]);
        assert_eq!(take_option(&mut list, "--data"), Ok(None));
        let mut list = args(&["extract", "src", "--data"]);
        assert!(take_option(&mut list, "--data").is_err());
    }

    #[test]
    fn diff_takes_two_data_folders_or_one_with_first() {
        assert_eq!(
            diff_command(&args(&["diff", "old/data", "data"])),
            Some(DiffCommand::Between("old/data".into(), "data".into()))
        );
        assert_eq!(
            diff_command(&args(&["diff", "--first", "data"])),
            Some(DiffCommand::First("data".into()))
        );
        for wrong in [
            &["diff"][..],
            &["diff", "data"],
            &["diff", "--first"],
            &["diff", "--last", "data"],
            &["diff", "a", "b", "c"],
            &["extract", "a", "b"],
        ] {
            assert_eq!(diff_command(&args(wrong)), None, "{wrong:?}");
        }
    }

    #[test]
    fn the_default_data_folder_is_the_standard_crates() {
        assert!(default_data_dir().join("edition.json").is_file());
    }

    #[test]
    fn the_text_folder_is_beside_the_data_folder() {
        assert_eq!(
            text_dir(Path::new("crates").join("standard").join("data").as_path()),
            Path::new("crates").join("standard").join("text")
        );
        assert_eq!(text_dir(Path::new("data")), Path::new("text"));
    }

    /// The files of the text folder that the Rust source `code` names in a
    /// string that starts with the folder, as the standard crate's
    /// `include_str!(concat!(env!("CARGO_MANIFEST_DIR"), …))` does.
    /// Comments do not count.
    fn text_files_named(code: &str) -> BTreeSet<String> {
        let start = concat!("\"/", "text/");
        let mut found = BTreeSet::new();
        for line in code.lines().filter(|l| !l.trim_start().starts_with("//")) {
            for (at, _) in line.match_indices(start) {
                let rest = &line[at + start.len()..];
                let name = rest.split('"').next().unwrap_or_default();
                found.insert(name.to_owned());
            }
        }
        found
    }

    /// Every `.rs` file in `dir` and the folders below it.
    fn rust_files(dir: &Path) -> Vec<PathBuf> {
        let mut found = Vec::new();
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                found.extend(rust_files(&path));
            } else if path.extension().is_some_and(|e| e == "rs") {
                found.push(path);
            }
        }
        found
    }

    #[test]
    fn a_text_file_is_named_by_a_string_that_starts_with_the_folder() {
        let q = '"';
        let code = format!(
            "pub const A: &str = include_str!(concat!(\n    env!({q}CARGO_MANIFEST_DIR{q}),\n    \
             {q}/text/a.json{q}\n));\n\
             // include_str!(concat!(env!({q}CARGO_MANIFEST_DIR{q}), {q}/text/b.json{q}));\n\
             const C: &str = {q}text/c.json does not load{q};\n"
        );
        assert_eq!(
            text_files_named(&code),
            BTreeSet::from(["a.json".to_owned()])
        );
    }

    /// A text file the standard crate reads, with `standard-text`, that no
    /// command writes would fail that build wherever the text folder is
    /// missing, as in the public repository. So every file it reads, its
    /// tests' included, is one `extract` writes from the XML or one it
    /// writes with no rows where it is missing; and `extract` writes nothing
    /// the crate does not read.
    #[test]
    fn the_text_files_extract_writes_are_the_ones_the_standard_crate_reads() {
        let src = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join("crates")
            .join("sigiledit-standard")
            .join("src");
        let mut read = BTreeSet::new();
        for file in rust_files(&src) {
            read.extend(text_files_named(&std::fs::read_to_string(&file).unwrap()));
        }
        let written: BTreeSet<String> = EXTRACTED_TEXT
            .into_iter()
            .chain(HAND_KEPT_TEXT.map(|(file, _, _)| file))
            .map(str::to_owned)
            .collect();
        assert_eq!(read, written);
    }

    #[test]
    fn a_missing_hand_kept_file_is_written_with_no_rows() {
        for (file, name, part) in HAND_KEPT_TEXT {
            let json = dataset_json(&no_text(name, "2026c", part)).unwrap();
            let dataset: Dataset<QuotedText> = serde_json::from_str(&json).unwrap();
            assert_eq!(dataset.dataset, name, "{file}");
            assert_eq!(dataset.edition, "2026c", "{file}");
            assert_eq!(dataset.part, part, "{file}");
            assert!(
                dataset.tables.is_empty() && dataset.rows.is_empty(),
                "{file}"
            );
        }
    }

    /// The file `extract` writes in place of a hand-kept one has the same
    /// dataset, edition and part as the one kept by hand.
    #[cfg(feature = "standard-text")]
    #[test]
    fn a_hand_kept_file_with_no_rows_is_the_kept_one_without_its_rows() {
        let kept = [
            sigiledit_standard::RULE_CONDITIONS_JSON,
            sigiledit_standard::PROFILE_TEXT_JSON,
        ];
        for ((file, name, part), json) in HAND_KEPT_TEXT.into_iter().zip(kept) {
            let kept: Dataset<QuotedText> = serde_json::from_str(json).unwrap();
            assert!(!kept.rows.is_empty(), "{file}");
            let none = no_text(name, &kept.edition, part);
            assert_eq!(
                (&none.dataset, &none.part),
                (&kept.dataset, &kept.part),
                "{file}"
            );
        }
    }

    /// A new, empty folder for one test, removed when dropped.
    struct TempDir(PathBuf);

    impl TempDir {
        fn new(test: &str) -> Self {
            let path = std::env::temp_dir()
                .join(format!("standard-extract-{test}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&path);
            std::fs::create_dir_all(&path).unwrap();
            Self(path)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn a_file_kept_by_hand_is_never_overwritten() {
        let dir = TempDir::new("write-if-missing");
        let path = dir.0.join("rule_conditions.json");
        write_if_missing(&path, "first\n").unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "first\n");
        write_if_missing(&path, "second\n").unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "first\n");
        let missing = dir.0.join("no-such-folder").join("ihe_ro.json");
        assert!(write_if_missing(&missing, "x").is_err());
    }
}
