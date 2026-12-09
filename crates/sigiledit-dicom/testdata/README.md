# Fixtures

Hand-built Part 10 files for the unit and integration tests of
`sigiledit-dicom`'s parser and writer. They are also the fuzz tests' seeds.

Each file is made by a builder in `src/testdata_build.rs`. The unit test
`committed_fixtures_match_their_builders` checks every file against its
builder; after changing a builder, rewrite the files with:

```sh
SIGILEDIT_BLESS_TESTDATA=1 cargo test -p sigiledit-dicom --lib committed_fixtures
```

Every identifier in them is synthetic. Unless the table says otherwise, a file
has a zero preamble, `DICM` and a meta group with (0002,0000), (0002,0001),
(0002,0002), (0002,0003), (0002,0010) and (0002,0012).

| File | Transfer syntax | Covers |
| --- | --- | --- |
| `explicit_le.dcm` | Explicit VR Little Endian | A legacy (0008,0000) group length; a defined-length SQ nested two levels, with defined-length items; an odd-length value kept as found; Specific Character Set; an "ACME RT 1.0" private block, with a UN whose reserved bytes are not zero and a private SQ of undefined length; 4 × 4 OW Pixel Data; (FFFC,FFFC) after Pixel Data |
| `implicit_le.dcm` | Implicit VR Little Endian | An undefined-length SQ with undefined-length items; an "ACME RT 1.0" private block with an undefined-length private element; Pixel Data; (FFFC,FFFC) after it |
| `explicit_be.dcm` | Explicit VR Big Endian | A defined-length SQ; an "ACME RT 1.0" private element; Pixel Data |
| `deflated.dcm` | Deflated Explicit VR Little Endian | A deflated body (made with `miniz_oxide`) with an "ACME RT 1.0" private element, Pixel Data and (FFFC,FFFC) after it |
| `encapsulated_j2k.dcm` | JPEG 2000 Lossless | Patient Name; encapsulated Pixel Data: an empty Basic Offset Table and two stub codestream fragments; (FFFC,FFFC) after it |
| `icon_image.dcm` | Explicit VR Little Endian | Pixel Data inside the Icon Image Sequence, then top-level Pixel Data |
| `raw_dataset.dcm` | None | A data set with no preamble, `DICM` or meta group |
| `writer_cases.dcm` | Explicit VR Little Endian | A legacy (0008,0000) group length; an unknown public element (0008,FFF0); an undefined-length (0008,1115) whose defined-length item 0 has its own (0008,0000) and (0020,0000) group lengths and a defined-length (0008,1140) with a defined-length item, and whose item 1 has an undefined length; an "ACME RT 1.0" private block; Patient Name; OB Pixel Data; (FFFC,FFFC) after it |
