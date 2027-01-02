//! Data the browser app leaves out of its first download (docs/dev/browser-app.md, "Parts loaded when asked for"): the
//! icon gallery, the templates' pictures, the interface's languages,
//! the maps' detailed layers, the faces that stand in for Calibri and other Office fonts. A native build
//! holds each part as it always did ([`embedded!`]); in the browser the first use of a part asks
//! for it, the shell fetches it from the page's server and gives it here ([`provide`]).
//!
//! A foundation crate: no workspace dependency, usable by every layer (`cargo xtask layers`).
//!
//! Role: fetch ui (wasm)
#![deny(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::unimplemented,
    clippy::todo,
    clippy::unreachable
)]

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};

/// The catalogue of Insert › Icons (`bicraft-lucide`).
pub const ICONS: &str = "icons.bin";
/// The names and pictures of the report templates (`bicraft-templates`).
pub const TEMPLATES: &str = "templates.bin";
/// The maps' detailed layers: 1:50m countries and lakes (`bicraft-render`).
pub const BASEMAP: &str = "basemap.bin";
/// The maps' towns and the countries' continents (`bicraft-render`).
pub const PLACES: &str = "places.bin";
/// The maps' smaller towns and the postal codes (`bicraft-render`).
pub const GEONAMES: &str = "geonames.bin";
/// The maps' regions and states, and the countries' names (`bicraft-render`).
pub const REGIONS: &str = "regions.bin";
/// The faces with Calibri's widths, each asked for by the first text that needs it
/// (`bicraft-render`): regular, bold, italic, bold italic.
pub const CALIBRI_FACES: [&str; 4] = [
    "metric-sans-regular.ttf",
    "metric-sans-bold.ttf",
    "metric-sans-italic.ttf",
    "metric-sans-bold-italic.ttf",
];
/// The faces with the widths of other Office fonts, as [`CALIBRI_FACES`]: for Arial, Times New Roman,
/// Courier New, Cambria and Georgia.
pub const OFFICE_FACES: [[&str; 4]; 5] = [
    [
        "arimo-regular.ttf",
        "arimo-bold.ttf",
        "arimo-italic.ttf",
        "arimo-bold-italic.ttf",
    ],
    [
        "tinos-regular.ttf",
        "tinos-bold.ttf",
        "tinos-italic.ttf",
        "tinos-bold-italic.ttf",
    ],
    [
        "cousine-regular.ttf",
        "cousine-bold.ttf",
        "cousine-italic.ttf",
        "cousine-bold-italic.ttf",
    ],
    [
        "caladea-regular.ttf",
        "caladea-bold.ttf",
        "caladea-italic.ttf",
        "caladea-bold-italic.ttf",
    ],
    [
        "gelasio-regular.ttf",
        "gelasio-bold.ttf",
        "gelasio-italic.ttf",
        "gelasio-bold-italic.ttf",
    ],
];
/// Emoji in colours, a font file packed with zlib (`bicraft-render`).
pub const EMOJI: &str = "color-emoji.ttf.zz";
/// Largest part accepted.
pub const MAX_PART_BYTES: usize = 8 << 20;

/// Where a part is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    /// Asked for; its answer has not come.
    Loading,
    Here(&'static [u8]),
    /// The server could not give it ([`retry`] asks again).
    Failed,
}

/// Every part asked for, and whether the shell has taken the request.
static PARTS: Mutex<BTreeMap<String, (State, bool)>> = Mutex::new(BTreeMap::new());
/// The answers taken so far ([`answered`]).
static ANSWERS: AtomicUsize = AtomicUsize::new(0);

fn parts() -> MutexGuard<'static, BTreeMap<String, (State, bool)>> {
    PARTS.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Where part `name` is; the first call asks for it.
pub fn state(name: &str) -> State {
    let mut parts = parts();
    if let Some(p) = parts.get(name) {
        return p.0;
    }
    parts.insert(name.to_string(), (State::Loading, false));
    State::Loading
}

/// Where part `name` is, `None` if nothing has asked for it; does not ask for it.
pub fn asked(name: &str) -> Option<State> {
    parts().get(name).map(|p| p.0)
}

/// Part `name` once it is here; the first call asks for it.
pub fn get(name: &str) -> Option<&'static [u8]> {
    match state(name) {
        State::Here(b) => Some(b),
        State::Loading | State::Failed => None,
    }
}

/// The parts asked for since the last call: the shell fetches them.
pub fn take_wanted() -> Vec<String> {
    parts()
        .iter_mut()
        .filter(|(_, p)| p.0 == State::Loading && !p.1)
        .map(|(name, p)| {
            p.1 = true;
            name.clone()
        })
        .collect()
}

/// Whether a part asked for is still to be fetched ([`take_wanted`]).
pub fn wanted() -> bool {
    parts().values().any(|p| p.0 == State::Loading && !p.1)
}

/// How many answers have come, a second one for a part that had failed included: what was drawn
/// without a part is drawn again when it changes.
pub fn answered() -> usize {
    ANSWERS.load(Ordering::Relaxed)
}

/// The shell's answer for part `name`: its bytes, or `None` when the server could not give it. A
/// part already here stays as it is; its bytes are kept for the life of the app.
pub fn provide(name: &str, bytes: Option<Vec<u8>>) {
    let mut parts = parts();
    let p = parts.entry(name.to_string()).or_insert((State::Loading, true));
    if matches!(p.0, State::Here(_)) {
        return;
    }
    p.0 = match bytes.filter(|b| !b.is_empty() && b.len() <= MAX_PART_BYTES) {
        Some(b) => State::Here(Box::leak(b.into_boxed_slice())),
        None => State::Failed,
    };
    ANSWERS.fetch_add(1, Ordering::Relaxed);
}

/// Asks again for a part that failed.
pub fn retry(name: &str) {
    if let Some(p) = parts().get_mut(name).filter(|p| p.0 == State::Failed) {
        *p = (State::Loading, false);
    }
}

/// The bytes of a part as `Option<&'static [u8]>`: compiled in natively, [`get`] in the browser.
#[macro_export]
macro_rules! embedded {
    ($name:expr, $bytes:expr) => {{
        #[cfg(not(target_arch = "wasm32"))]
        let part: Option<&'static [u8]> = Some($bytes);
        #[cfg(target_arch = "wasm32")]
        let part: Option<&'static [u8]> = $crate::get($name);
        part
    }};
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_part_is_asked_for_once_and_again_after_a_failure() {
        let name = "a-part";
        let asked = || take_wanted().iter().any(|n| n == name);
        assert!(!asked());
        assert_eq!(super::asked(name), None, "looking does not ask");
        assert_eq!(get(name), None);
        assert!(wanted());
        let before = answered();
        assert!(asked() && !asked(), "one request, however often it is read");
        provide(name, None);
        assert_eq!(state(name), State::Failed);
        assert!(!asked(), "a failure is not asked for again on its own");
        let failed = answered();
        retry(name);
        assert!(asked());
        provide(name, Some(vec![7]));
        assert!(before < failed && failed < answered(), "each answer counts");
        assert_eq!(get(name), Some(&[7][..]));
        // a late failure or a retry takes nothing back
        provide(name, None);
        retry(name);
        assert_eq!(get(name), Some(&[7][..]));
        assert!(!asked());
    }
}
