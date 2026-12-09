// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// The web build's calls into the File System Access API (requirement 1.3),
// for `src/web.rs`. Each function does one thing the browser does
// asynchronously; every decision is made in Rust. Nothing here sends a
// request: files are read from and written to the user's own folders.
//
// A function fails with the browser's DOMException, whose name Rust maps to
// an error kind: NotAllowedError when permission is denied, NotFoundError
// when a file or folder is gone.

const READWRITE = { mode: "readwrite" };

// File › Open Folder…: one folder, which may be changed. Fails with an
// AbortError when the user cancels.
export async function pickDirectory() {
  return await window.showDirectoryPicker(READWRITE);
}

// File › Open File…: one or more files, which may be changed.
export async function pickFiles() {
  return await window.showOpenFilePicker({ multiple: true });
}

// Asks for permission to change what `handle` holds, unless it is granted
// already.
export async function ensureWritable(handle) {
  if ((await handle.queryPermission(READWRITE)) === "granted") {
    return;
  }
  if ((await handle.requestPermission(READWRITE)) !== "granted") {
    throw new DOMException(
      `Permission to change ${handle.name} was not given.`,
      "NotAllowedError",
    );
  }
}

// The name of a file or folder handle.
export function handleName(handle) {
  return handle.name;
}

// The file `handle` holds: its bytes, size and modification time in
// milliseconds since 1970.
export async function readFile(handle) {
  const file = await handle.getFile();
  return [new Uint8Array(await file.arrayBuffer()), file.size, file.lastModified];
}

// The folder `dir`, walked whole: one entry per folder and file under it,
// each `[path, kind, bytes, size, lastModified]` with `path` the names from
// `dir` down. `kind` is "folder", "file", or "unread" for a file in a
// folder named `listedOnly` (ignoring case), or one that could not be
// read; its bytes are then null. With `startListedOnly`, `dir` is itself
// inside such a folder, so none of its files are read.
export async function readTree(dir, listedOnly, startListedOnly) {
  const out = [];
  const walk = async (folder, path, listOnly) => {
    const entries = [];
    for await (const [name, handle] of folder.entries()) {
      entries.push([name, handle]);
    }
    entries.sort(([a], [b]) => (a < b ? -1 : a > b ? 1 : 0));
    for (const [name, handle] of entries) {
      const at = [...path, name];
      if (handle.kind === "directory") {
        out.push([at, "folder", null, 0, 0]);
        await walk(handle, at, listOnly || name.toLowerCase() === listedOnly);
      } else if (listOnly) {
        const file = await handle.getFile();
        out.push([at, "unread", null, file.size, file.lastModified]);
      } else {
        try {
          const [bytes, size, lastModified] = await readFile(handle);
          out.push([at, "file", bytes, size, lastModified]);
        } catch (error) {
          if (error && error.name === "NotAllowedError") {
            throw error;
          }
          out.push([at, "unread", null, 0, 0]);
        }
      }
    }
  };
  await walk(dir, [], Boolean(startListedOnly));
  return out;
}

// The folder at `path` under `root`, each name a folder that is there.
export async function folderAt(root, path) {
  let folder = root;
  for (const name of path) {
    folder = await folder.getDirectoryHandle(name);
  }
  return folder;
}

// The names from `root` down to `handle`, or null when `handle` is not
// inside `root`.
export async function resolveIn(root, handle) {
  return await root.resolve(handle);
}

// Creates the folder `name` in `dir`.
export async function createFolder(dir, name) {
  await dir.getDirectoryHandle(name, { create: true });
}

// The file `name` in `dir`, which must be there: a NotFoundError when it is
// gone.
export async function fileIn(dir, name) {
  return await dir.getFileHandle(name);
}

// Fails unless the file `handle` holds still has `size` and
// `lastModified`; a negative `size` checks nothing.
async function unchanged(handle, size, lastModified) {
  if (size < 0) {
    return;
  }
  const file = await handle.getFile();
  if (file.size !== size || file.lastModified !== lastModified) {
    throw new DOMException(
      `${handle.name} has changed since it was opened; open its folder again to read it as it is now`,
      "InvalidModificationError",
    );
  }
}

// Writes `bytes` to the file `handle` whole. The browser writes to a file
// of its own and puts it in place on `close`, so the file is never half
// written. Returns its size and modification time once written.
export async function writeFile(handle, bytes, size, lastModified) {
  await unchanged(handle, size, lastModified);
  const writable = await handle.createWritable();
  try {
    await writable.write(bytes);
    await writable.close();
  } catch (error) {
    await writable.abort().catch(() => {});
    throw error;
  }
  const file = await handle.getFile();
  return [file.size, file.lastModified];
}

// Creates the file `name` in `dir`, which must not be there, holding
// `bytes`. When it cannot be written whole, it is removed again. Returns its
// size and modification time once written.
export async function createFile(dir, name, bytes) {
  let there = true;
  try {
    await dir.getFileHandle(name);
  } catch (error) {
    if (error && error.name === "NotFoundError") {
      there = false;
    } else {
      throw error;
    }
  }
  if (there) {
    throw new DOMException(`${name} already exists`, "InvalidModificationError");
  }
  const handle = await dir.getFileHandle(name, { create: true });
  try {
    return await writeFile(handle, bytes, -1, 0);
  } catch (error) {
    await dir.removeEntry(name).catch(() => {});
    throw error;
  }
}

// Removes the file `name` from `dir`, if it still has `size` and
// `lastModified`.
export async function removeFile(dir, name, size, lastModified) {
  await unchanged(await dir.getFileHandle(name), size, lastModified);
  await dir.removeEntry(name);
}

// Removes the empty folder `name` from `dir`.
export async function removeFolder(dir, name) {
  await dir.removeEntry(name);
}
