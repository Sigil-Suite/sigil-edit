# Sigil Edit

SigilEdit is a local DICOM tag editor with RT-aware graphics, written in Rust, with a [Slint](https://slint.dev) UI and a wgpu renderer.

## Not for clinical use

SigilEdit is a DICOM inspection and editing utility. It is not a medical device.

It is not intended for diagnosis or for treatment decisions.

Any object edited with SigilEdit must be verified in your clinical system before it is used clinically.

The app shows this statement the first time it starts and opens only once the user accepts it. It is always available in Help › About SigilEdit and Help › Not for Clinical Use Statement. SigilEdit writes no "not for clinical use" mark into any file.

## Layout

The repository is one Cargo workspace with one crate per core. Each core sits behind its own public API, so Sigil can adopt it without the rest of the app.

| Crate | Holds |
| --- | --- |
| `crates/sigiledit-dicom` | The DICOM library: parse and write |
| `crates/sigiledit-standard` | Bundled DICOM Standard data, extracted from one pinned edition (see its `data/README.md`). Its `text` folder, the text quoted from the Standard and the IHE-RO Technical Framework, is left out of the public repository and of default builds (see *Standards text* below) |
| `crates/sigiledit-model` | The data model: workspace and commands |
| `crates/sigiledit-save` | The save engine |
| `crates/sigiledit-render` | The renderer |
| `crates/sigiledit-mcp` | The MCP bridge |
| `crates/sigiledit` | The app: the Slint UI over the cores. A library, which builds the window so tests can open it headless, and the `sigiledit` binary, which runs it |
| `crates/web-smoke` | The web build's smoke test, which drives the packaged web build in headless Chrome. A crate of its own, test-only, so it builds without the desktop app. Not shipped |
| `tools/repo-rules` | Checks this repository's own rules. Not shipped |
| `tools/standard-extract` | Extracts the bundled DICOM Standard datasets from the pinned edition's DocBook XML. A build-time tool; not shipped |
| `tools/icon-gen` | Generates the app icon's files (the Windows `.ico`, the macOS `.icns`, and the PNG the app shows) from `assets/icon/sigiledit-icon.svg`, the icon's one source. The app's build script runs it; a build-time tool, not shipped |
| `tools/installer-meta` | The Windows installer's version, file name and identity (publisher Sigil Suite, product Sigil Edit, app id `com.sigil-suite.sigiledit`), for the release pipeline. `installer-meta <Cargo.toml> [<version>]`; the version, when given, replaces the workspace's, for the older installer the install check upgrades from. A build-time tool; not shipped |
| `tools/dmg-layout` | Lays out the macOS disk image's window: renders its background picture at 1× and 2× from `assets/dmg/background.svg`, its one source, with the words set in the IBM Plex Sans SemiBold the app ships, and writes the window's `.DS_Store` itself; `inspect` reads a `.DS_Store` back for the pipeline's check. A build-time tool; not shipped |
| `tools/macos-bundle` | Assembles the macOS app bundle, `Sigil Edit.app`, and writes its `Info.plist` (bundle id `com.sigil-suite.sigiledit`, display name Sigil Edit, the version from `Cargo.toml`, the `.icns`, and a `.dcm` document type for Finder's Open With), for the release pipeline. A build-time tool; not shipped |
| `tools/test-corpus` | Generates the synthetic DICOM test corpus (requirement 14.1) for the tests. Not shipped. Third-party and donated test files go in the git-ignored `corpus/third-party` (see its `README.md`) |

The app icon has one source, `assets/icon/sigiledit-icon.svg`. Every other size and format is generated from it in the build by `tools/icon-gen`, never drawn by hand: the app's build script writes them to Cargo's build folder, and the windows (title bar and taskbar), the First launch dialog and the About box show the generated PNG. In a Windows build the script also compiles the `.ico` into `sigiledit.exe` as its resource icon, with `winresource`.

Rules, checked by the unit tests in `tools/repo-rules`:

- No crate except `sigiledit` depends on Slint, and no crate depends on `sigiledit`.
- No core crate reaches into another crate's source files; cores use each other only through their public APIs.
- Dependencies come from crates.io or from this workspace only.
- Every source file (`.rs`, `.slint`) starts with the MPL 2.0 header.
- No file outside `crates/sigiledit-standard/text/` reads a file in it except under `#[cfg(feature = "standard-text")]`, and `PUBLIC-EXCLUDE` lists that folder and nothing else.

## Build and run

You need a stable Rust toolchain ([rustup](https://rustup.rs)). On Linux, Slint also needs the fontconfig, freetype, xkbcommon, Wayland and X11 development packages.

```sh
cargo build                          # build every crate
cargo run -p sigiledit               # run the app
cargo run -p sigiledit -- <path>...  # run it and open files, folders, zip archives or a DICOMDIR
cargo build -p sigiledit --release   # an optimised build of the app
```

### Settings

SigilEdit remembers its panel sizes, the tag table's column widths, its theme (Dark, Light or Match System), that the user accepted the "Not for clinical use" statement for the current major version, the output folder copies were last written to, and the IHE-RO profiles selected in Tools › Compliance Profiles (none on first run), in one small JSON file in the user's config folder. It holds no DICOM data, though the output folder's path can name a patient, and nothing in it is sent anywhere.

| Platform | Settings file |
| --- | --- |
| Windows | `%APPDATA%\SigilEdit\settings.json` |
| macOS | `~/Library/Application Support/SigilEdit/settings.json` |
| Linux | `$XDG_CONFIG_HOME/SigilEdit/settings.json`, or `~/.config/SigilEdit/settings.json` |

Delete the file to go back to the default layout, the Match System theme and no IHE-RO profile; the statement then shows again on the next start. A build with a newer major version also shows the statement again.

### Recovering unsaved edits

On the desktop, SigilEdit autosaves the list of pending edits (the edit commands and the paths of the files they change, never a copy of a file) within a few seconds of each change, so that after a crash the next start can offer them back in *Recover unsaved edits*. It is the one file written before a save besides the settings, and never a DICOM file.

| Platform | Recovery file |
| --- | --- |
| Windows | `%LOCALAPPDATA%\SigilEdit\recovery.json` |
| macOS | `~/Library/Application Support/SigilEdit/recovery.json` |
| Linux | `$XDG_DATA_HOME/SigilEdit/recovery.json`, or `~/.local/share/SigilEdit/recovery.json` |

It holds patient data, so it stays in the user's own account: on macOS and Linux only the user can read it (mode `0600`, in a `0700` folder when SigilEdit creates it), and on Windows it is in the user's local, non-roaming app-data folder. It exists only while there are pending edits: saving, discarding, undoing every edit, or quitting with *Discard* deletes it. Nothing in it is sent anywhere. The web build keeps no recovery file.

One running copy of SigilEdit owns the recovery file at a time, through a lock on the empty `recovery.json.lock` beside it. A second copy started while the first is running neither offers the first copy's edits nor autosaves its own.

### Saving

Nothing is written to a DICOM file until the user saves. File › Save (Ctrl+S) opens *Save changes*, which says how many files in how many folders will be overwritten before anything is written. A save is all or nothing: it writes each file to a hidden temporary file (`.<name>.sigiledit-tmp`) in its own folder and reads it back to check it byte for byte, then backs up each original, and only then swaps each temporary file in. If any step fails, the temporary files and backups made are removed, any file already swapped in is restored from its backup, and no file changes. A file changed on disk since it was opened is not overwritten until the user chooses *Reload and re-apply edits* or *Overwrite anyway*. Saving clears the undo history.

Each step of a save is recorded in a journal, `save-journal.json`, beside the recovery file and as private as it, which is deleted once the save is done. If SigilEdit is killed during a save, the next start finishes the save, or rolls it back from the backups when it cannot, and says which in *Interrupted save*; every file of the save is then all old or all new. If neither is possible because files are missing, nothing is changed, and the journal and backups are kept. The web build keeps no journal.

Backups are on by default, and always on when a save in place changes more than one file, so that an interrupted save can be rolled back. They go in `.sigiledit-backups/<date>` (for example `.sigiledit-backups/2026-12-07`) in the deepest folder the saved files share, or in a folder the user chooses, with the files' folders mirrored beneath. An existing backup is never overwritten: a clash gets a new name, such as `ct-001 (2).dcm`. SigilEdit never removes backups; delete them yourself when you no longer need them. The web build saves too: see *Web build* below.

*Save changes* has a *UIDs* group, in both save modes. *Keep existing UIDs (default)*, chosen each time the dialog opens, writes every file with the UIDs it has. *New SOP Instance UIDs for edited files, references in loaded files updated* gives each file with a pending edit a new SOP Instance UID, which its Media Storage SOP Instance UID (0002,0003) follows, and points every reference to the old UID in the loaded files at the new one. A file changed only by such a reference keeps its own UID but is written too. Study, Series and Frame of Reference UIDs are not changed. References in files that are not loaded are not updated, and a reference to a SOP Instance UID several loaded files share is left as it is (Tools › Regenerate UIDs… lets you pick the file it means). The dry run lists each new UID and each reference updated, and the change log has a row for each. The loaded files change only when the save is written.

When a pending edit, or the *New SOP Instance UIDs* choice, changes a SOP Instance, Series Instance, Study Instance or Frame of Reference UID while a DICOMDIR is open, *Save changes* warns that the DICOMDIR will no longer match. Ticking *Rebuild DICOMDIR* there, or choosing Tools › Rebuild DICOMDIR…, makes a save in place write each DICOMDIR opened again, listing the loaded files of its folder as saved: one more file of the same all-or-nothing save, written through a temporary file and backed up like the others. While *Rebuild DICOMDIR* is ticked, the warning says the DICOMDIR will be rebuilt to match instead.

File › Write Copies… (Ctrl+Shift+S) opens the same dialog in *Write copies* mode, which leaves the opened files untouched. It writes the edited files, and the unedited ones when *Also copy the N unedited files* is ticked, to the chosen output folder, laid out as *Patient / Study / Series* (each file named by the *File names* pattern, such as `{Modality}_{SOPInstanceUID}.dcm`) or as *Mirror source* (each file at its path under the folders opened, a zip entry under its archive's name). A name already taken in the output folder is renamed, skipped or overwritten as *If a file exists* says; two copies of one write never take one name, ignoring case, and no copy replaces an opened file. The copies are first written and verified in a hidden temporary folder beside the output folder (`.<name>.sigiledit-tmp`), then moved in; if any step fails, the copies moved in are removed and any file they replaced put back, so the output folder is as it was. A DICOMDIR is never written. Files opened from a zip can only be written as copies. After the write, the pending edits and the undo history are dropped and the workspace shows the opened files as they are on disk.

The dialog's *Dry run* column shows exactly what the save will write, and writes nothing: how many files and tags, one row per file with what changes in it, and the change log. It is worked out again whenever an option changes. File › Dry Run… opens the dialog at it.

Every save writes a change log, one row per changed tag: file, tag, old value, new value, source (*You* or *Agent*), action and whether it was written against a warning. It is kept as `changelog-<date>-<time>.json` beside the recovery file, as private as it. With *Also export it as CSV and JSON* ticked (the default), it is also written as `changelog.csv` and `changelog.json` into the output folder for copies, or into the save's dated backup folder for a save in place, never over a file already there. File › Export Change Log… writes the last save's log as CSV and JSON to a folder you pick. Like backups, SigilEdit never removes change logs. The web build keeps none.

### Compliance report

View › Compliance (Ctrl+4) shows the Compliance view: for the set of objects chosen in its *Scope* menu (every open file, the files selected in the patient tree, a patient, a study or a series), one row per rule per file, *Passed*, *Failed* or *Not checked*, for every DICOM rule and every rule of the IHE-RO profiles selected in Tools › Compliance Profiles, each with its object, the rule, a link to its PS3.3 or IHE-RO section, the attribute and *Go to tag*. It shows the results of the checks run after every change, pending edits included; *Re-check* and Tools › Check Compliance… (F7) run them again.

*Export report…* writes the report as `compliance-report.html` and `compliance-report.csv` to a folder you pick, each stating the bundled DICOM edition, the profiles checked and the date. A name already taken there gets ` (2)` and so on; no file is replaced, and nothing else is written. It first warns that a report can contain patient identifiers and offers *Leave out patient identifiers*, on by default: the files then hold no patient name, ID or birth date, UID, file name or attribute value, and name each object by a label such as *RT Plan 1*. With it off, they name patients, objects and files as the view does. The web build shows the view, and its export is disabled.

### Web build

The web build is the same app compiled to WebAssembly with `wasm-bindgen`, served as static files: `index.html`, the JavaScript glue, the `.wasm` file, and the favicon, web app icons and manifest `icon-gen web` generates from the one icon source. There is no server code. It runs in Chrome and Edge: support is decided by whether the browser has the File System Access API, never by its name, through `file_access_supported` (`crates/sigiledit/src/web_support.rs`), which the page can call as `fileAccessSupported()`. The page's entry script, `start.js`, checks the same features before it loads anything (`web/support.js`, kept in step with the Rust rule by a unit test): a browser without them, Safari and Firefox among them, gets the unsupported-browser page instead of the editor. It explains why, links to the desktop app, Chrome and Edge, and has no way to continue anyway; the editor's JavaScript glue and WebAssembly are never requested there, and nothing is read. The page's link targets are in `web/unsupported.js`.

File › Open File…, Open Folder… and Open DICOMDIR… (which picks the folder the DICOMDIR is in), and *Choose…* for the output and backup folders, use the browser's own pickers; no native dialog is shown. What is picked is read whole into memory, so a save runs the same save engine, step by step, on that copy; once it has succeeded there, its net effect (new folders and files, then replaced files) is written to the picked folders through the browser, each file replaced in one step. If the browser refuses any of it (permission denied, a file or folder gone, or a file changed since it was opened), what was already written is put back, the dialog says why, and the edits stay pending. Temporary files never reach the disk; backups and exported change logs do, as on the desktop. Files picked one by one can be replaced, but nothing can be written beside them, so save them with backups off, or open their folder instead.

The web build keeps no settings, recovery file, journal or change log of its own, so the "Not for clinical use" statement shows at every start, and nothing is kept after a reload: open the files again. Private Dictionaries…, the CSV, change log and report exports, links to the Standard, dropping files onto the window and *Agent Access (MCP)…* are not in it. No request carries file content: the page loads only its own files, under a content security policy that allows nothing else.

To package it by hand, with the `wasm32-unknown-unknown` target and `wasm-bindgen-cli` at the version of `wasm-bindgen` in `Cargo.lock`:

```sh
ci/web/package.sh <out-dir>    # then serve <out-dir> from any static web server
```

### Network

SigilEdit makes no network request of its own. The tag info card's facts come from the DICOM Standard bundled with the app; its links to the Standard on dicom.nema.org and to Innolitics, the citation it shows in place of a definition or condition (*PS3.3 C.8.8.14, Table C.8-50*, a link to that table), and the Compliance view's links to each rule's source, open in the system browser only when the user clicks one. An exported compliance report loads nothing: its links are followed only if its reader clicks one.

## Tests

Tests follow the test pyramid: many unit tests, fewer integration tests, and fewest end-to-end tests, of which a few are smoke tests. Pull-request gates run unit, integration and smoke tests only; the full end-to-end suite runs nightly and before releases.

| Tier | Where it lives | Command |
| --- | --- | --- |
| Unit | `#[cfg(test)] mod tests` beside the code it tests | `cargo test --workspace --lib --bins` |
| Integration | `crates/<crate>/tests/integration/<name>.rs`, the modules of one test binary per crate, `tests/integration/main.rs` | `cargo test --workspace --test 'integration*'` |
| Smoke | End-to-end tests named `smoke_<name>` | `cargo test --workspace --test 'e2e*' -- smoke_` |
| End-to-end | `crates/sigiledit/tests/e2e/<name>.rs` and `crates/web-smoke/tests/e2e/web.rs`, likewise the modules of `tests/e2e/main.rs`; every test that is not a smoke test is marked `#[ignore = "e2e"]` | `cargo test --workspace --test 'e2e*' -- --include-ignored` |

Because end-to-end tests that are not smoke tests are ignored by default, a plain `cargo test` runs exactly the pull-request tiers: unit, integration and smoke. Cargo reports an error for a tier's command while no test file of that tier exists yet.

Each crate has one test binary per tier, whose `main.rs` declares a module for each file beside it, so the app is linked once per tier rather than once per file. A new test file is a module there: add `mod <name>;` to `main.rs`. To run one file's tests, give its module as the filter, such as `cargo test -p sigiledit --test e2e -- --include-ignored save::`. A test that needs a process of its own can still be a binary of its own, `tests/integration_<name>.rs` or `tests/e2e_<name>.rs`: `crates/sigiledit/tests/integration_compliance_background.rs` is one, as it runs Slint's event loop, which a process can start only once.

The unit tests in `tools/repo-rules` hold the tiers in place: every test file directly in a `tests` folder is named `integration_<name>.rs` or `e2e_<name>.rs`; every file in `tests/integration/` or `tests/e2e/` is a module that folder's `main.rs` declares, so none is left out of the build; in an end-to-end file (in `tests/e2e/`, or named `e2e_<name>.rs`) every test is either a `smoke_` test that runs by default or carries `#[ignore = "e2e"]`; and no test outside one is named `smoke_` or marked `#[ignore = "e2e"]`.

## Continuous integration

`azure-pipelines.yml` (with templates in `ci/templates`) runs on Azure Pipelines:

| Job | Runs on | Does |
| --- | --- | --- |
| Format | Every run | `cargo fmt --all --check` |
| Desktop (Windows) | Every run | First, except on nightly and manual runs, the paths `PUBLIC-EXCLUDE` lists are deleted, so the job builds and tests the public tree. Clippy, the tests by tier, and a release build for `x86_64-pc-windows-msvc`. Clippy, the tests and the installer's build tools link with `rust-lld.exe`, which ships with Rust; the release build, and local builds, link with `link.exe`. On nightly and manual runs, which keep the Standard's text, clippy also runs with the `standard-text` feature, and so do the unit tests of the four crates that read the text (`sigiledit-standard`, `sigiledit-model`, `sigiledit` and `standard-extract`); the text does not depend on the platform, so only this job runs them. Outside pull requests, the installer (see below), installed per user, as an upgrade and for all users, checked and uninstalled on the agent |
| Web (wasm32) | Every run | First, on every run, the paths `PUBLIC-EXCLUDE` lists are deleted. Clippy, also of the `sigiledit` library with the smoke test's hook; a check that the MCP bridge is not in the web build; the web build packaged with the smoke test's hook, with `wasm-bindgen-cli` installed from its prebuilt release, and its smoke test in headless Chrome. Outside pull requests, the web build packaged as published |
| Desktop (macOS) | Nightly and manual runs only, never a pull request | The tests by tier, release builds for `aarch64-apple-darwin` and `x86_64-apple-darwin`, and the universal app in a `.dmg` (see below); no clippy |

Clippy runs as `cargo clippy --workspace --all-targets --locked -- -D warnings` on Windows, and with `--target wasm32-unknown-unknown` on Web, so any warning fails the build. A pull request is therefore tested on Windows and built for the web, but not tested on macOS until the next nightly run, and only ever as the public tree, without the Standard's text: the `standard-text` feature is linted and unit-tested on the next nightly run (see *Standards text*).

| Run | Tests |
| --- | --- |
| Pull request (build validation policy on `main`), push to `main` | Unit, integration and smoke |
| Nightly at 02:00 UTC on `main`, and any manual run (the release run) | Unit, integration and the full end-to-end suite |

Pushes to `main`, nightly runs and manual runs publish the desktop apps as pipeline artifacts. Pull-request builds and builds of `factory/*` branches never publish artifacts.

The web artifact, `sigiledit-web`, is the web build as one folder of static files, ready to serve (`ci/web/package.sh`). It is published only by nightly runs and manual runs of `main`, and deployed nowhere. Its smoke test (`crates/web-smoke/tests/e2e/web.rs`, a crate of its own so the Web job builds it without the desktop app) needs the build packaged with `--test-hook`, which adds a hook that hands the app a folder of the browser's origin private file system in place of the folder picker; the published build has no hook. It runs only in the Web job, which sets `SIGILEDIT_WEB_DIST` and starts ChromeDriver; elsewhere it passes without a browser.

The Windows artifact, `sigiledit-windows`, is an installer, `SigilEdit-<version>-x64-setup.exe` (for example `SigilEdit-0.1.1-x64-setup.exe`, with the version from `Cargo.toml`), built with Inno Setup 6 from `ci/windows/sigiledit.iss`. At its start it asks whether to install **for me only** or **for all users**. For me only is the default: it asks for no admin rights and installs to `%LOCALAPPDATA%\Programs\Sigil Edit`. For all users asks for admin rights and installs to `C:\Program Files\Sigil Edit`, with the Start menu shortcut for all users. A silent install (`/VERYSILENT`) chooses with `/CURRENTUSER` or `/ALLUSERS`, and with neither installs for the current user. Either way it adds a Start menu shortcut and an Apps and features entry with an uninstaller. A newer version installed over an older one (the app id `com.sigil-suite.sigiledit` stays the same) upgrades it in place, in the same folder and the same mode without asking again, and asks a running Sigil Edit to close first. Uninstalling from Apps and features, in either mode (an all-users install asks for admin rights), removes the program folder, the Start menu shortcut and the Apps and features entry, and leaves the user's own files under `%LOCALAPPDATA%\SigilEdit`, such as `recovery.json`. Every run that builds the installer also installs it silently on the agent three ways, checks each and uninstalls it (`ci/windows/smoke-install.ps1`): per user with no switch; over an older installer, built unsigned from the same script with the version `0.0.1` and never published, checking that it upgrades in place with one Apps and features entry showing the new version; and for all users with `/ALLUSERS`. The bare `sigiledit.exe` is no longer published.

The macOS artifact, `sigiledit-macos`, is a disk image, `SigilEdit-<version>-macos-universal.dmg`, holding `Sigil Edit.app` and a link to Applications to drag it onto. The app's `Contents/MacOS/sigiledit` is one universal binary, joined with `lipo` from the Apple Silicon and Intel release builds; its `Info.plist` comes from `tools/macos-bundle` and its `.icns` from `tools/icon-gen`. The scripts are in `ci/macos`. Every run that builds it also mounts it and checks the app's layout, architectures and `Info.plist`, and the window's layout below. The bare `sigiledit` binaries are no longer published.

The disk image mounts as a volume named Sigil Edit, with the app's icon in Finder's sidebar and on the desktop, and opens as one install window of about 640 × 400 points, with no toolbar, sidebar, path bar or status bar: `Sigil Edit.app` on the left and the Applications link on the right, as large icons, over a purple background with an arrow from one to the other and the words "Drag Sigil Edit to Applications". To install, drag Sigil Edit onto Applications, then eject the disk image. The background (`.background/background.tiff`, the 1× and 2× renders of `assets/dmg/background.svg` in one TIFF), the volume icon (`.VolumeIcon.icns`, the app's `.icns`) and the window's `.DS_Store` are hidden. The build writes the layout itself (`ci/macos/make-dmg.sh` with `tools/dmg-layout`), without AppleScript or Finder, so it works on a build agent with no one signed in; the pipeline's check fails if the image lacks the background, the volume icon or its flag, or a `.DS_Store` naming the background and the positions of the app and the link.

The installer, and the `sigiledit.exe` inside it, are signed through Azure Artifact Signing only on nightly runs and manual runs of `main`, and the pipeline fails if either signature is not valid. Manual runs of other branches, pull requests and `factory/*` builds build the installer unsigned and reference no signing resource. The first signing run of `main` waits for the owner to permit the pipeline to use the service connection `sigil-signing` and the variable group `sigil-signing-windows`, once each.

The signing uses the `TrustedSigning@0` task (`ci/templates/artifact-signing.yml`). An `AzureCLI@2` step just before it writes the federated token of `sigil-signing` to a file in the agent's temp folder, and the task signs in with that token as a workload identity; a later step deletes the file. An Azure CLI login made by an earlier step does not reach the task, because `AzureCLI@2` clears its login when the step ends. That task is deprecated in favour of `AzureArtifactSigning`; moving to it is a later change, once its inputs are checked.

On nightly runs and manual runs of `main`, the app is signed with the Developer ID Application certificate and the hardened runtime, notarized with `notarytool` and stapled, and so is the `.dmg`; the pipeline fails unless both pass `codesign --verify --strict`, `spctl --assess` and `stapler validate`. The script (`ci/macos/sign-and-notarize.sh`) imports the certificate into a temporary keychain with Apple's Developer ID G2 intermediate certificate, without which macOS does not count the certificate as a valid signing identity. Our `.p12` holds the intermediate already; for one that does not, the script adds the copy it downloads from Apple and checks against a pinned SHA-256. If it still finds none, it prints how many identities the keychain holds, how many are valid, whether they are the team's, and macOS's reason, without the certificate's name or the Team ID. Manual runs of other branches build the `.dmg` unsigned, and pull requests and `factory/*` builds reference no signing resource. The first signing run of `main` waits for the owner to permit the pipeline to use the secure files `sigil-developer-id.p12` and `sigil-notary-key.p8` and the variable group `sigil-signing-macos`, once each. Before the merge of a branch that changes the packaging, run the pipeline by hand on that branch: it builds and checks the unsigned `.dmg`, so the packaging is seen working before `main` signs it.

To check a signed release by hand, use a Mac that has never run SigilEdit: download the `.dmg` from the pipeline's artifacts, open it and drag Sigil Edit to Applications; it should start without an unidentified-developer warning, and its menu shortcuts should use Cmd. Finder lists Sigil Edit under Open With for a `.dcm` file. The app does not yet receive macOS's open-file event, so a folder dropped on the Dock icon, or a file opened from Finder, starts or brings forward the app without opening it in the workspace; open it with File › Open instead, or drop it onto the window.

Early releases may show a Microsoft Defender SmartScreen warning ("Windows protected your PC") even though they are signed: SmartScreen trusts a new signing identity only once it has built up reputation from downloads. Until then, choose **More info**, check that the publisher is the one in the installer's Digital Signatures tab, and choose **Run anyway**. The warning stops appearing as reputation is established.

Before a pull request, also run:

```sh
cargo fmt --check
cargo clippy --all-targets --locked -- -D warnings
```

## Licence

SigilEdit is licensed under the [Mozilla Public License 2.0](LICENSE). Every source file starts with this header:

```
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.
```

### Standards text

`crates/sigiledit-standard` holds data from the DICOM Standard, whose text NEMA holds the copyright in, and the content requirements of the IHE-RO Technical Framework (Rev. 3.0), whose text IHE International holds the copyright in. Its `data` and `rules` folders hold structured data only: tags, keywords, names, VRs, VMs, Types, modules and IODs with their usage, enumerated values and defined terms, UIDs, context group codes and meanings, table and section labels, and everything written for SigilEdit itself (summaries, reasons, expressions). Text quoted from either document, the attributes' definitions and conditions, the IOD modules' conditions and the IHE-RO requirements' wording, is kept in `crates/sigiledit-standard/text/`, keyed by the same ids. Until NEMA and IHE International give permission to reproduce it, that folder is left out of the public repository (`PUBLIC-EXCLUDE` lists it) and out of default builds.

The Cargo feature `standard-text` compiles the folder in, and with it the app shows the definitions, conditions and requirements as the documents word them. It is off by default in every crate and every build, the release and web builds included, as a binary that carries the text reproduces it as much as the repository does. Without it, the app shows where each text is instead: the tag info card cites the attribute's part, section and table (*PS3.3 C.7.1.1, Table C.7-1*) as a link that opens that page of the Standard on dicom.nema.org, and the Compliance view, its report and the IHE-RO checks show our own summary with the rule's citation. To build with the text where the folder is present: `cargo run -p sigiledit --features standard-text`. See `crates/sigiledit-standard/data/README.md`.

#### Getting the standards text back

A copy of the public repository has no `crates/sigiledit-standard/text` folder, so a build with `--features standard-text` fails there until the folder is made again. Most of it can be extracted from the pinned edition of the DICOM Standard, which NEMA publishes as DocBook XML. From the repository's root, download the six parts the extractor reads, run `standard-extract extract` on them, and build with the feature:

```sh
for part in 03 04 05 06 15 16; do
  mkdir -p docbook/part$part
  curl -o docbook/part$part/part$part.xml \
    https://dicom.nema.org/medical/dicom/2026c/source/docbook/part$part/part$part.xml
done
cargo run --release -p standard-extract -- extract docbook
cargo build -p sigiledit --features standard-text
```

The edition in the address is the one `crates/sigiledit-standard/data/edition.json` pins; `extract` refuses a part whose SHA-256 differs from the pin (see *Rebuilding the data* in `crates/sigiledit-standard/data/README.md`). It writes the data folder again, unchanged, and writes the attributes' definitions and conditions and the IOD modules' conditions to the text folder. The `docbook` folder is not committed: delete it afterwards.

Two files of the text folder cannot be extracted, so `extract` writes each with no rows where it is missing, and never changes one that is there. The IHE-RO requirements' wording (`ihe_ro.json`) was copied by hand from the IHE-RO Technical Framework PDFs that `crates/sigiledit-standard/rules/README.md` names, and cannot be made again from anything in the repository, so such a build shows those rules' summaries and citations in its place. The sentence each hand-coded condition rule codes (`rule_conditions.json`) was picked by hand from its attribute's definition; the app does not show it apart from that definition, which is extracted. The tests run with `standard-text` need the text folder as it is kept, so they are not for such a tree.

A build with the text is for your own use. It reproduces text whose copyright NEMA and IHE International hold, and whether you may redistribute it is your own licensing question.

### Fonts

SigilEdit bundles IBM Plex Sans (Regular and SemiBold) and IBM Plex Mono (Regular, SemiBold and Italic), from IBM's `@ibm/plex-sans` and `@ibm/plex-mono` 1.1.0 releases, compiled into the app so nothing has to be installed. They are used under the SIL Open Font License 1.1, which ships with them at [`crates/sigiledit/ui/fonts/OFL.txt`](crates/sigiledit/ui/fonts/OFL.txt).

### Made with Slint

SigilEdit's UI is made with [Slint](https://slint.dev), used under the [Slint Royalty-free License](https://slint.dev/terms-and-conditions#royalty-free). As that licence requires, the app's About text credits Slint and shows Slint's About widget.
