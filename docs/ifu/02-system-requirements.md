# System requirements

## Windows

- 64-bit Windows (x64), Windows 10 or Windows 11.
- No administrator rights to install for yourself; administrator rights to
  install for all users.

## macOS

- macOS 11 (Big Sur) or later, on a Mac with Apple silicon or an Intel
  processor. The app is one universal app for both.

## Web

- Google Chrome or Microsoft Edge, on any system they run on. The web build
  needs the browser's File System Access feature, to open and save your
  files; Safari and Firefox do not have it, and get a page that says so.
- Graphics and the beam's-eye view need WebGPU. Without it, the Graphics tab
  says so, and everything else works.

## Screen and graphics

- A window of at least 1024 × 700 pixels.
- A graphics card is not required. Sigil Edit uses one when there is one,
  and the computer's software renderer when there is not, which is slower.
- On a Windows computer with two graphics cards, Sigil Edit asks for the
  faster one. Windows' **Settings › System › Display › Graphics** can choose
  the other for Sigil Edit.
- If the app's window does not draw correctly on Windows, see
  [Troubleshooting](#troubleshooting).

## Supported DICOM objects

<!-- ifu:dicom-objects -->
SigilEdit carries the DICOM Standard, edition 2026c. It opens and edits the tags of any DICOM file, names each of the Standard's 173 Storage SOP Classes, and checks every value against its VR and VM. These objects are checked further:

| Object | Storage SOP Classes | Conditions (Type 1C, 2C) | References | Coded values |
| --- | --- | --- | --- | --- |
| RT Plan | RT Plan Storage | Yes | Yes | Yes |
| RT Structure Set | RT Structure Set Storage | Yes | Yes | Yes |
| RT Dose | RT Dose Storage | Yes | Yes | Yes |
| CT Image | CT Image Storage, CT Image Storage - For Processing | Yes | Yes |  |
| MR Image | MR Image Storage | Yes | Yes |  |
| Enhanced MR Image | Enhanced MR Image Storage | Yes |  |  |
| Positron Emission Tomography Image | Positron Emission Tomography Image Storage | Yes | Yes |  |
| Nuclear Medicine Image | Nuclear Medicine Image Storage | Yes | Yes |  |
| Spatial Registration | Spatial Registration Storage |  | Yes |  |
| Deformable Spatial Registration | Deformable Spatial Registration Storage |  | Yes |  |
| RT Image | RT Image Storage |  |  | Yes |
| RT Ion Plan | RT Ion Plan Storage |  |  | Yes |
| RT Beams Treatment Record | RT Beams Treatment Record Storage |  |  | Yes |
| RT Brachy Treatment Record | RT Brachy Treatment Record Storage |  |  | Yes |
| RT Treatment Summary Record | RT Treatment Summary Record Storage |  |  | Yes |
| RT Ion Beams Treatment Record | RT Ion Beams Treatment Record Storage |  |  | Yes |
<!-- /ifu:dicom-objects -->

Graphics draws image series of CT, MR, PET and NM, with the RT Structure Set,
RT Dose and RT Plan that share their Frame of Reference. Sigil Edit also
opens folders, zip archives and a DICOMDIR.
