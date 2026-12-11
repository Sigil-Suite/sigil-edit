// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// Decides what loads (requirement 1.4). In a browser with the File System
// Access API it loads the editor: the WebAssembly beside this file, which
// starts the app (`web_main` in `src/web.rs`). In any other browser it
// shows the unsupported-browser page instead, and loads nothing of the
// editor: the JavaScript glue and the WebAssembly are imported only once
// the check has passed, so they are never requested here.
//
// No top-level `await`: a browser that runs modules but cannot parse it
// would reject the whole module, and show a blank page instead of the
// warning. A browser with JavaScript turned off gets the warning from the
// page's `<noscript>` copy of it, in `index.html`.

import { fileAccessSupported } from "./support.js";
import { showUnsupported } from "./unsupported.js";

// Ctrl+wheel, and a trackpad's pinch, which the browser sends as one,
// zoom the graphics viewports (SE-69), never the page: the listener is not
// passive, so it may stop the browser's own zoom. The event still reaches
// the canvas, and the app.
function keepPageZoom(event) {
  if (event.ctrlKey) {
    event.preventDefault();
  }
}

if (fileAccessSupported()) {
  document.documentElement.classList.add("editor");
  window.addEventListener("wheel", keepPageZoom, { passive: false });
  import("./sigiledit.js").then(({ default: init }) => init());
} else {
  showUnsupported(document.getElementById("unsupported"));
}
