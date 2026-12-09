// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// Whether this browser can run the web build (requirements 1.3, 1.4): it
// needs the File System Access API, the file-access feature. Support is
// decided by the feature alone, never by the browser's name.
//
// This is the rule of `file_access_supported` in `src/web_support.rs`, in
// JavaScript, because `start.js` must answer before it loads anything of
// the editor, the WebAssembly included. A unit test there checks that both
// list the same features.

// What the web build needs of the browser, each as a path from the global
// `window`: the pickers that open files and folders, and the origin
// private file system's entry point, which the same API provides.
export const REQUIRED_FEATURES = [
  "showOpenFilePicker",
  "showDirectoryPicker",
  "navigator.storage.getDirectory",
];

// Whether the browser this runs in has `path`, a dotted path from the
// global object such as `navigator.storage.getDirectory`, as anything but
// `undefined` or `null`.
export function browserHas(path) {
  let at = globalThis;
  for (const name of path.split(".")) {
    if (at === undefined || at === null) {
      return false;
    }
    at = at[name];
  }
  return at !== undefined && at !== null;
}

// Whether the File System Access API is present, as `has` tells for each
// of `REQUIRED_FEATURES`: true only when all of them are.
export function fileAccessSupported(has = browserHas) {
  return REQUIRED_FEATURES.every((feature) => has(feature));
}
