; This Source Code Form is subject to the terms of the Mozilla Public
; License, v. 2.0. If a copy of the MPL was not distributed with this
; file, You can obtain one at https://mozilla.org/MPL/2.0/.
;
; The Sigil Edit installer for Windows, built with Inno Setup 6 by
; ci/windows/build-installer.ps1. It asks at its start whether to install
; for me only (the default: no admin prompt, %LOCALAPPDATA%\Programs) or for
; all users (an admin prompt, Program Files and the all-users Start menu).
; A silent install chooses with /CURRENTUSER or /ALLUSERS, and is per user
; with neither. An upgrade keeps the earlier choice and folder.
;
; Nothing here is hard-coded. The identity, version and file name come from
; tools/installer-meta (`cargo run -p installer-meta -- Cargo.toml`), and
; the files from build-installer.ps1, as /D definitions:
;
;   Version, AppId, AppName, Publisher, ExeName, OutputBaseFilename
;   ExeFile    the (already signed) sigiledit.exe to install
;   IconFile   sigiledit.ico from tools/icon-gen
;   OutputDir  the folder to write the installer to
;
; Signing happens outside Inno Setup, in the pipeline: the exe before this
; script runs, the installer after.

#ifndef Version
  #error Pass /DVersion and the other definitions: see ci/windows/build-installer.ps1
#endif
#ifndef AppId
  #error Pass /DAppId
#endif
#ifndef AppName
  #error Pass /DAppName
#endif
#ifndef Publisher
  #error Pass /DPublisher
#endif
#ifndef ExeName
  #error Pass /DExeName
#endif
#ifndef OutputBaseFilename
  #error Pass /DOutputBaseFilename
#endif
#ifndef ExeFile
  #error Pass /DExeFile
#endif
#ifndef IconFile
  #error Pass /DIconFile
#endif
#ifndef OutputDir
  #error Pass /DOutputDir
#endif

#define IconName ExtractFileName(IconFile)

[Setup]
AppId={#AppId}
AppName={#AppName}
AppVersion={#Version}
AppVerName={#AppName} {#Version}
AppPublisher={#Publisher}
VersionInfoCompany={#Publisher}
VersionInfoProductName={#AppName}
VersionInfoProductTextVersion={#Version}
; Per user by default, in %LOCALAPPDATA%\Programs, with no admin prompt.
; The dialog at the start, or /ALLUSERS on the command line, installs for
; all users instead: {autopf} is then Program Files (64-bit, as
; ArchitecturesInstallIn64BitMode is set), {autoprograms} the all-users
; Start menu, and the Apps and features entry goes under HKLM.
PrivilegesRequired=lowest
PrivilegesRequiredOverridesAllowed=commandline dialog
DefaultDirName={autopf}\{#AppName}
; An upgrade (the same AppId) installs in the earlier mode and folder,
; without asking again. Both are Inno Setup's defaults, stated so that
; nobody turns them off by accident.
UsePreviousPrivileges=yes
UsePreviousAppDir=yes
; Asks a running Sigil Edit to close before its files are replaced.
CloseApplications=yes
DefaultGroupName={#AppName}
DisableProgramGroupPage=yes
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
OutputDir={#OutputDir}
OutputBaseFilename={#OutputBaseFilename}
SetupIconFile={#IconFile}
; The icon of the Apps and features entry.
UninstallDisplayIcon={app}\{#IconName}
UninstallDisplayName={#AppName}
WizardStyle=modern
Compression=lzma2
SolidCompression=yes

[Files]
Source: "{#ExeFile}"; DestDir: "{app}"; DestName: "{#ExeName}"; Flags: ignoreversion
Source: "{#IconFile}"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
; The Start menu shortcut, with the Sigil Edit icon.
Name: "{autoprograms}\{#AppName}"; Filename: "{app}\{#ExeName}"; IconFilename: "{app}\{#IconName}"
