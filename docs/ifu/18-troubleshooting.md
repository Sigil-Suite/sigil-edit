# Troubleshooting

## Problems and what to do

| Problem | What to do |
| --- | --- |
| A file is not opened, and *Files skipped* lists it | It is not a DICOM file, or it is damaged. The dialog gives the reason. |
| Graphics stays black, and the status bar says no renderer is available | The computer has no graphics adapter Sigil Edit can use, not even a software one. Tags can still be edited. |
| The web build shows *This browser can't open and save your files* | Use Chrome or Edge, or the desktop app. |
| Graphics in the web build shows a panel about WebGPU | The browser has no WebGPU. Update it, or use the desktop app. |
| The 3D view says *Volume not drawn* and gives a reason | The graphics device could not draw the volume, or there is nothing of it to draw. A reason from the device (or, in the web build, from the browser's WebGPU) is shown as the device gave it: try the desktop app, or another graphics card. |
| On Windows the window draws badly or not at all | Start Sigil Edit with the environment variable `SLINT_BACKEND` set to `winit-femtovg` or `winit-software`. Deleting `%LOCALAPPDATA%\SigilEdit\direct3d-12-gpu.txt` makes it look at the graphics card again. |
| A save stops with *changed on disk* | Another program changed the file. Choose *Reload and re-apply edits*, or *Overwrite anyway*. |
| The layout or theme is not what you want | Window › Reset Panel Layout, or the View menu's theme items. Deleting the settings file goes back to the defaults, and shows the statement again. |
| An agent cannot connect | Turn agent access on in Tools › Agent Access (MCP)…, and allow the agent when Sigil Edit asks. |
| A file opened from Finder does not appear (macOS) | Use File › Open, or drop the file onto the window. |

Sigil Edit keeps no log file. It prints its messages to the terminal it was
started from, if any: start it from a terminal to see them.

## Where settings and data are kept

The **settings file** holds the panel sizes, the column widths, the theme,
that you accepted the statement, the last output folder, the compliance
profiles, and the agent access settings. It holds no DICOM data, though the
output folder's path can name a patient.

| Platform | Settings file |
| --- | --- |
| Windows | `%APPDATA%\SigilEdit\settings.json` |
| macOS | `~/Library/Application Support/SigilEdit/settings.json` |
| Linux | `$XDG_CONFIG_HOME/SigilEdit/settings.json`, or `~/.config/SigilEdit/settings.json` |

The **data folder** holds the recovery file (`recovery.json`), the save
journal while a save runs, the change logs (`changelog-<date>-<time>.json`),
the de-identification reports and saved values, and the job history
(`jobs/`). Only your user account can read it.

| Platform | Data folder |
| --- | --- |
| Windows | `%LOCALAPPDATA%\SigilEdit` |
| macOS | `~/Library/Application Support/SigilEdit` |
| Linux | `$XDG_DATA_HOME/SigilEdit`, or `~/.local/share/SigilEdit` |

Backups are kept in `.sigiledit-backups/<date>` beside the saved files, or
in the folder you chose. The web build keeps none of these.
