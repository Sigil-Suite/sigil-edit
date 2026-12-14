# Installing, updating and removing

## Windows

**Install.** Run `SigilEdit-<version>-x64-setup.exe`. It asks whether to
install **for me only** (the default, with no administrator prompt, in
`%LOCALAPPDATA%\Programs\Sigil Edit`) or **for all users** (with an
administrator prompt, in `C:\Program Files\Sigil Edit`). It adds a Start menu
shortcut and an entry in Apps and features. These instructions are installed
beside the app, as `SigilEdit-IFU-<version>.html`.

Early releases may show a Microsoft Defender SmartScreen warning ("Windows
protected your PC") although they are signed. Choose **More info**, check
that the publisher is the one on the installer's Digital Signatures tab, and
choose **Run anyway**.

**Update.** Run the newer installer. It replaces the older version in the
same folder, for the same users, and asks a running Sigil Edit to close
first.

**Remove.** In **Settings › Apps**, choose Sigil Edit and **Uninstall**. This
removes the program, its shortcut and its entry. Your own files in
`%LOCALAPPDATA%\SigilEdit` and `%APPDATA%\SigilEdit`, such as the settings,
are kept; delete those folders to remove them too.

## macOS

**Install.** Open `SigilEdit-<version>-macos-universal.dmg`, drag Sigil Edit
onto Applications, then eject the disk image. These instructions are inside
the app, in `Sigil Edit.app/Contents/Resources`.

**Update.** Quit Sigil Edit, then drag the newer version onto Applications
and choose to replace the old one.

**Remove.** Quit Sigil Edit and move it from Applications to the Bin. Your
own files in `~/Library/Application Support/SigilEdit` are kept; delete that
folder to remove them too.

## Web

There is nothing to install. Open the web build's address in Chrome or Edge.
A reload gets the version the site serves now. Closing the tab ends it:
the web build keeps nothing in the browser. These instructions are served
beside it, as `ifu.html`.
