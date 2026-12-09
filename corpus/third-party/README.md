# Third-party and donated DICOM files

This folder holds the parts of the test corpus (requirement 14.1) that are not generated:

- test files shipped with open-source DICOM libraries;
- selected de-identified files from public collections;
- donated real-world files, especially vendor RT objects, added over time.

**Nothing in this folder is committed except this README.** `.gitignore` ignores everything else here. Files can sit directly in the folder or in subfolders of any depth, for example one subfolder per source.

Whoever adds files must first check that:

- their licence allows us to keep and test with them;
- they are de-identified and hold no real patient data.

## The tests that use it

```sh
cargo test -p sigiledit-dicom --test integration -- corpus::
```

This test parses every file in this folder and its subfolders, except this README. Each file must write back byte-identical and take a single-element edit that changes only that element and the length fields requirement 9.2 allows. A file that is not a DICOM Part 10 file is reported as skipped, with its reason, and does not fail the test, because library test sets hold invalid files on purpose. The test passes when the folder holds only this README.

Filling this folder for the nightly run is not set up yet.

## The synthetic corpus

The synthetic part of the corpus is generated, never committed. The test above generates it into the build output. To write it by hand:

```sh
cargo run -p test-corpus -- target/corpus
```

`target/corpus/manifest.json` gives each file's expected answers. The `test-corpus` crate's documentation describes the layout, the manifest, the failures and the encoding cases.
