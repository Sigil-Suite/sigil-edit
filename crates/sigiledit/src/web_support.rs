// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Whether a browser can run the web build (requirement 1.3): it needs the
//! File System Access API, the file-access feature, to open and save the
//! user's files. Support is decided by the feature alone, never by the
//! browser's name: a browser that calls itself Chrome but lacks the feature
//! is not supported.
//!
//! This module only answers the question; in the web build the answer is
//! exported to JavaScript as `fileAccessSupported()`. What loads is decided
//! before the WebAssembly can answer, so `web/support.js` holds the same
//! rule in JavaScript for the page's entry script (requirement 1.4), and a
//! test here keeps the two listing the same features.

/// What the web build needs of the browser, each as a path from the global
/// `window`: the pickers that open files and folders, and the origin
/// private file system's entry point, which the same API provides.
pub const REQUIRED_FEATURES: [&str; 3] = [
    "showOpenFilePicker",
    "showDirectoryPicker",
    "navigator.storage.getDirectory",
];

/// Whether the File System Access API is present, as `has` tells for each
/// of [`REQUIRED_FEATURES`]: true only when all of them are.
pub fn file_access_supported(has: impl Fn(&str) -> bool) -> bool {
    REQUIRED_FEATURES.iter().all(|feature| has(feature))
}

/// Whether the web build opens `url` in a new tab when the user follows a
/// link (story 1052): the IFU served beside the page
/// ([`crate::ifu::WEB_IFU_FILE`]), and `https://` pages such as the Sigil
/// Factory site. Nothing else, so no link can lead the page to a file of
/// the user's or another scheme.
pub fn opens_in_new_tab(url: &str) -> bool {
    url == crate::ifu::WEB_IFU_FILE || url.starts_with("https://")
}

/// Whether the browser this runs in has `path`, a dotted path from the
/// global `window` such as `navigator.storage.getDirectory`, as anything
/// but `undefined` or `null`.
#[cfg(target_arch = "wasm32")]
pub fn browser_has(path: &str) -> bool {
    let mut at: wasm_bindgen::JsValue = js_sys::global().into();
    for name in path.split('.') {
        if at.is_null() || at.is_undefined() {
            return false;
        }
        match js_sys::Reflect::get(&at, &name.into()) {
            Ok(value) => at = value,
            Err(_) => return false,
        }
    }
    !at.is_null() && !at.is_undefined()
}

/// [`file_access_supported`] in the browser this runs in, for the page
/// that decides what loads.
#[cfg(target_arch = "wasm32")]
#[wasm_bindgen::prelude::wasm_bindgen(js_name = fileAccessSupported)]
pub fn file_access_supported_here() -> bool {
    file_access_supported(browser_has)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A browser that has exactly `features`, whatever it calls itself.
    fn browser(features: &'static [&'static str]) -> impl Fn(&str) -> bool {
        move |feature| features.contains(&feature)
    }

    // @req-1.3 @unit
    #[test]
    fn a_browser_with_the_file_access_feature_is_supported() {
        assert!(file_access_supported(browser(&REQUIRED_FEATURES)));
    }

    // @req-1.3 @unit
    #[test]
    fn a_browser_without_the_feature_is_not_supported() {
        assert!(!file_access_supported(browser(&[])));
    }

    // @req-1.3 @unit
    #[test]
    fn each_part_of_the_feature_is_needed() {
        for missing in REQUIRED_FEATURES {
            let has = |feature: &str| feature != missing && REQUIRED_FEATURES.contains(&feature);
            assert!(!file_access_supported(has), "without {missing}");
        }
    }

    // @req-1.3 @unit: Given a browser that calls itself Chrome but lacks
    // the file-access feature, when the support check runs, then it is
    // treated as unsupported.
    #[test]
    fn a_browser_that_calls_itself_chrome_without_the_feature_is_not_supported() {
        let chrome_by_name = browser(&[
            "navigator.userAgent",
            "navigator.vendor",
            "chrome",
            "navigator.storage",
        ]);
        assert!(!file_access_supported(chrome_by_name));
    }

    /// The page's own copy of the rule (`web/support.js`), which decides
    /// whether the editor or the unsupported-browser page loads.
    const SUPPORT_JS: &str = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/web/support.js"));

    /// The quoted strings of `REQUIRED_FEATURES` in [`SUPPORT_JS`].
    fn js_required_features() -> Vec<&'static str> {
        let start = SUPPORT_JS
            .find("REQUIRED_FEATURES = [")
            .expect("support.js lists REQUIRED_FEATURES");
        let list = &SUPPORT_JS[start..];
        let list = &list[..list.find(']').expect("the list ends")];
        list.split('"').skip(1).step_by(2).collect()
    }

    // @req-1.4 @unit: the page checks the same feature as the app, so a
    // browser without it gets the unsupported-browser page, and one with it
    // the editor.
    #[test]
    fn the_page_checks_the_same_features_as_the_app() {
        assert_eq!(js_required_features(), REQUIRED_FEATURES);
        assert!(SUPPORT_JS.contains("REQUIRED_FEATURES.every("));
    }

    // @req-1.4 @unit: support is never decided by the browser's name.
    #[test]
    fn the_page_never_asks_for_the_browsers_name() {
        for name in ["userAgent", "vendor", "appName", "appVersion", "platform"] {
            assert!(!SUPPORT_JS.contains(name), "support.js reads {name}");
        }
    }

    /// The unsupported-browser page's link targets (`web/unsupported.js`),
    /// which it sets when JavaScript runs.
    const UNSUPPORTED_JS: &str =
        include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/web/unsupported.js"));
    /// The page, with the `<noscript>` copy of the unsupported-browser page
    /// that a browser with JavaScript turned off shows.
    const INDEX_HTML: &str = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/web/index.html"));

    /// Each `name: "target"` entry of `LINKS` in [`UNSUPPORTED_JS`].
    fn js_links() -> Vec<(&'static str, &'static str)> {
        let start = UNSUPPORTED_JS
            .find("LINKS = {")
            .expect("unsupported.js has LINKS");
        let list = &UNSUPPORTED_JS[start..];
        let list = &list[..list.find("};").expect("LINKS ends")];
        list.lines()
            .filter_map(|line| {
                let (name, target) = line.trim().split_once(": \"")?;
                Some((name, target.trim_end_matches("\",")))
            })
            .collect()
    }

    /// Each `data-link` of the `<noscript>` copy in [`INDEX_HTML`], with its
    /// `href`.
    fn noscript_links() -> Vec<(&'static str, &'static str)> {
        // The element, which comes after the page's comments that name it.
        let start = INDEX_HTML.rfind("<noscript>").expect("a <noscript> copy");
        let copy = &INDEX_HTML[start..];
        let copy = &copy[..copy.find("</noscript>").expect("it ends")];
        copy.split("data-link=\"")
            .skip(1)
            .map(|rest| {
                let (name, rest) = rest.split_once('"').unwrap();
                let rest = rest.trim_start();
                let target = rest
                    .strip_prefix("href=\"")
                    .and_then(|rest| rest.split_once('"'))
                    .map(|(target, _)| target)
                    .unwrap_or_else(|| panic!("the {name} link has an href next"));
                (name, target)
            })
            .collect()
    }

    // @req-1.4 @unit: a browser with JavaScript turned off gets the same
    // warning, with the same links, as `unsupported.js` shows.
    #[test]
    fn the_noscript_page_links_where_the_script_does() {
        let mut script = js_links();
        let mut noscript = noscript_links();
        assert_eq!(script.len(), 4, "{script:?}");
        script.sort_unstable();
        noscript.sort_unstable();
        assert_eq!(noscript, script);
    }

    // The bare domain's forwarding drops the path, so the project's links
    // name the `www` host.
    #[test]
    fn the_project_links_use_the_www_host() {
        let project = |links: Vec<(&'static str, &'static str)>| {
            let mut project: Vec<_> = links
                .into_iter()
                .filter(|(_, target)| target.contains("sigil-suite.com"))
                .collect();
            project.sort_unstable();
            project
        };
        let expected = vec![
            ("desktop", "https://www.sigil-suite.com/sigiledit/"),
            (
                "statement",
                "https://www.sigil-suite.com/sigiledit/#not-for-clinical-use",
            ),
        ];
        assert_eq!(project(js_links()), expected);
        assert_eq!(project(noscript_links()), expected);
        for text in [UNSUPPORTED_JS, INDEX_HTML] {
            assert!(!text.contains("//sigil-suite.com"));
        }
    }

    // @req-1.13 @unit: the page's floor for the editor's canvas is the
    // windows' minimum size, so that below it the page scrolls rather than
    // squeezing the window under its minimum.
    #[test]
    fn the_canvas_floor_is_the_windows_minimum_size() {
        let rule = &INDEX_HTML[INDEX_HTML
            .find("html.editor canvas#canvas {")
            .expect("the page sizes the editor's canvas")..];
        let rule = &rule[..rule.find('}').expect("the rule ends")];
        let floor = |property: &str| {
            let value = rule
                .split(&format!("{property}: max(100%, "))
                .nth(1)
                .unwrap_or_else(|| panic!("the canvas's {property} has a floor: {rule}"));
            let value = &value[..value.find("px) !important;").expect("in px, !important")];
            value.parse::<u32>().expect("a number of px")
        };
        let (width, height) = (floor("width"), floor("height"));
        assert_eq!((width, height), (1024, 700));
        for (name, slint) in [
            (
                "statement-window.slint",
                include_str!(concat!(
                    env!("CARGO_MANIFEST_DIR"),
                    "/ui/statement-window.slint"
                )),
            ),
            (
                "app-window.slint",
                include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/ui/app-window.slint")),
            ),
        ] {
            assert!(
                slint.contains(&format!(
                    "\n    min-width: {width}px;\n    min-height: {height}px;\n"
                )),
                "{name}'s window has the minimum size {width} × {height}"
            );
        }
    }

    #[test]
    fn the_name_is_never_asked_for() {
        let asked = std::cell::RefCell::new(Vec::new());
        file_access_supported(|feature| {
            asked.borrow_mut().push(feature.to_owned());
            true
        });
        assert_eq!(*asked.borrow(), REQUIRED_FEATURES);
    }

    // Story 1052: the web build opens its IFU and https:// pages in a new
    // tab, and nothing else.
    #[test]
    fn only_the_ifu_and_web_pages_open_in_a_new_tab() {
        assert!(opens_in_new_tab("ifu.html"));
        assert!(opens_in_new_tab(crate::ifu::FACTORY_URL));
        for url in [
            "javascript:alert(1)",
            "file:///etc/passwd",
            "http://example.com/",
            "index.html",
            "",
        ] {
            assert!(!opens_in_new_tab(url), "{url}");
        }
    }

    // Story 1052: the unsupported-browser page links to the IFU served
    // beside it, in both its copies, and the packaging copies it there.
    #[test]
    fn the_page_links_to_the_ifu_and_the_package_carries_it() {
        let link = format!("href=\"{}\"", crate::ifu::WEB_IFU_FILE);
        assert_eq!(INDEX_HTML.matches(&link).count(), 2, "{link}");
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .ancestors()
            .nth(2)
            .expect("the repository root");
        let package = std::fs::read_to_string(root.join("ci").join("web").join("package.sh"))
            .expect("the web packaging script");
        assert!(package.contains(crate::ifu::WEB_IFU_FILE));
    }
}
