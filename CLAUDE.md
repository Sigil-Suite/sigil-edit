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
