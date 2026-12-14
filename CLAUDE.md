# Working in this repository

The README holds the layout, the test tiers and their commands, and what the pipeline runs.
This file adds what a change must get right that the tests you run may not show.

## Before you finish

Run these, and fix what they report, before you call a change done:

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo clippy --workspace --all-targets --locked --target wasm32-unknown-unknown -- -D warnings
cargo clippy --workspace --lib --features sigiledit/web-test-hook --locked --target wasm32-unknown-unknown -- -D warnings
cargo test --workspace --locked --no-fail-fast --lib --bins
cargo test --workspace --locked --no-fail-fast --doc
cargo test --workspace --locked --no-fail-fast --test 'integration*'
cargo test --workspace --locked --no-fail-fast --test 'e2e*' -- smoke_
```

The two wasm32 clippy commands are the Web job's, as `azure-pipelines.yml` runs them. F13
reached its pull request without compiling for wasm32, and only the pull request's build
found it. The factory's machine has the wasm32 target, so the check runs there; elsewhere,
add it once with `rustup target add wasm32-unknown-unknown`.

## A change users can see updates the Instructions for Use

The Instructions for Use (IFU) ship with every build: in the app (Help › Instructions for
Use), beside the installed app, in the web build and with the release. Their sources are
the Markdown in `docs/ifu/`, one file per section in the order `docs/ifu/order.txt` gives.
A change a user can see (a menu item, a dialog, a default, a limit, where a file is kept)
updates `docs/ifu/` in the same pull request: the section that describes it, its
screenshot if the screen changed, and `crates/sigiledit-facts/known-limitations.md` if it
adds or lifts a limitation.

Some parts are generated from the code, between `<!-- ifu:NAME -->` and
`<!-- /ifu:NAME -->` markers, and never edited by hand: the version, the menus and
shortcuts, the "Not for clinical use" statement, the DICOM objects and the known
limitations. `tools/ifu`'s unit tests fail the build when one is stale, when a menu item
or shortcut is missing, when the version differs from the workspace's, when a marker is
unknown, or when a screenshot is linked but missing or committed but not linked.

```sh
cargo run -p ifu -- update     # rewrite the generated parts from the code
cargo run -p ifu -- check      # what the tests check, without writing
# redraw every screenshot in docs/ifu/images, headless, light theme, 1440 × 900
SIGILEDIT_IFU_SHOTS=1 cargo test -p sigiledit --test integration_ifu_screenshots
```

A screenshot test that draws a new screen adds its picture to `docs/ifu/images/` and links
it from a section; one that no longer draws a screen removes both. The redraw needs wgpu's
software adapter (on Linux, Mesa's lavapipe); without one the test says so and draws
nothing. Look at each picture you redraw before you commit it.

## Tests pass on Windows, macOS and Linux

A change is often written and tested on Linux, but a pull request into `main` runs every
tier on Windows as well (and the Web job), and the macOS job runs only on the nightly and
manual runs, so a macOS-only failure shows after the merge. A test that passes on Linux can
still fail on Windows or macOS, and nothing shows it until that pull request or that run. So
write tests that hold on every platform:

- **Separators.** Windows shows a path with `\`. Never write an expected path that the app
  shows, or that comes from `Path::display` or `to_string_lossy`, as a literal with `/`.
  Build it from parts: `Path::new("exports").join("old").display().to_string()`. Or compare
  `Path`s, which compare by component. To key a map by a path and compare it with one
  string, normalise it first: `.replace('\\', "/")`.
- **Canonical paths.** On Windows `canonicalize` gives a path that starts with `\\?\` (or
  `\\?\UNC\`), which the app never shows. In the `sigiledit` crate's tests, write the path
  the app shows with `SessionDir::shown(relative)`.
- **File names.** The Windows and macOS file systems ignore case: two names that differ only
  in case are one file there.
- **Open files.** Windows cannot delete or rename a file while it is open. Drop a handle
  before you remove or replace its file.

A path that is only passed to the file system may use `/`: Windows accepts it. The rules
above are for text compared with what the app shows.

Without `--no-fail-fast`, `cargo test` stops at the first test binary that fails, so one
failure can hide others behind it: run every tier with `cargo test --no-fail-fast`, not only
the one that failed. The pipeline does the same: its test steps pass `--no-fail-fast`, and
the later test steps run after an earlier one failed, so a run shows every failing test at
once. Packaging and signing still run only when every step passed.
