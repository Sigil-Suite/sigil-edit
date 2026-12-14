# Intended purpose

## What Sigil Edit is for

Sigil Edit opens DICOM files on your own computer, shows their tags, and lets
you change them. It understands radiotherapy objects: it draws CT, MR and PET
series with their RT Structure Sets, RT Doses and RT Plans, and shows a
beam's-eye view of each beam. It checks objects against the DICOM Standard
and the IHE-RO profiles, compares files, and writes de-identified copies.

Typical uses are to inspect an export from a planning system, correct a tag
before an import, check what a system wrote, or prepare test and research
data.

## Intended users

Medical physicists, dosimetrists and other staff who work with radiotherapy
DICOM data and know what the tags they change mean. No training in the app
is needed beyond these instructions.

## Use environment

An office or department workstation: Windows or macOS, or Chrome or Edge for
the web build. Sigil Edit works on files on that computer, or on drives it
can reach. It needs no network, and it makes no network request of its own.

## Not for clinical use

Sigil Edit shows this statement the first time it starts, and starts only
once you accept it. It is always in Help › Not for Clinical Use Statement and
Help › About SigilEdit.

<!-- ifu:statement -->
> **Not for clinical use**
>
> SigilEdit is a DICOM inspection and editing utility. It is not a medical device.
>
> It is not intended for diagnosis or for treatment decisions.
>
> Any object edited with SigilEdit must be verified in your clinical system before it is used clinically.
<!-- /ifu:statement -->

Sigil Edit writes no "not for clinical use" mark into any file it saves.

## Headings that do not apply

These instructions follow the headings of EU MDR Annex I 23.4, as a medical
device's would, and leave out those that do not apply to a software tool
that is not a medical device: clinical benefits and performance,
contraindications and side effects, sterility and reprocessing, implants,
radiation emitted, medicinal or animal substances, and calibration. Sigil
Edit has no residual risks to a patient of its own, as it is not used
clinically; the risks to your data are in
[Warnings and precautions](#warnings-and-precautions).
