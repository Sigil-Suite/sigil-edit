// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// The unsupported-browser page (requirement 1.4, design page "Unsupported
// browser"): what a browser without the File System Access API shows in
// place of the editor. The page is in `index.html`; this sets its links
// and shows it. It only links: it fetches nothing, and nothing on it opens
// the editor.

// Where the page's links go, all here so that a change of target touches
// one place. The desktop download and the statement have no public page
// yet; these are placeholders on the project's domain until they do.
export const LINKS = {
  // "Download SigilEdit for Mac or Windows". Placeholder.
  desktop: "https://www.sigil-suite.com/sigiledit/",
  // "Get Google Chrome".
  chrome: "https://www.google.com/chrome/",
  // "Get Microsoft Edge".
  edge: "https://www.microsoft.com/edge",
  // "Read the statement": the "Not for clinical use" statement, kept in
  // the README and in Help › About SigilEdit. Placeholder.
  statement: "https://www.sigil-suite.com/sigiledit/#not-for-clinical-use",
};

// Sets each `[data-link]` in `page` to its target in `LINKS`, then shows
// `page`.
export function showUnsupported(page) {
  for (const link of page.querySelectorAll("a[data-link]")) {
    link.href = LINKS[link.dataset.link];
    link.rel = "noopener noreferrer";
  }
  page.hidden = false;
}
