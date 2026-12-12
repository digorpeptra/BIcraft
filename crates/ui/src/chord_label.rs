//! Shortcut labels in the platform's key names: every chord the UI shows (tooltips, the command
//! palette, the shortcut list, hints in sentences) goes through [`label`]. The chords are written
//! as the registry declares them (`Ctrl+Shift+P`, `Ctrl+click`, French `Ctrl+Maj+P`); `Ctrl` is
//! egui's `command` modifier, Cmd on macOS, and `Control` the Control key itself on every
//! platform. On macOS a chord reads with the system's symbols in its order, Control, Option,
//! Shift, Command (`⇧⌘P`, `⌃Tab`); elsewhere it reads as written. Key names are not translated
//! text: the catalogue's sentences carry them, this only swaps the modifiers.
//! Role: format keyboard (ui)

use egui::os::OperatingSystem;

/// A modifier as the labels write it.
#[derive(Clone, Copy, PartialEq)]
enum Mod {
    /// `Ctrl`: egui's `command` (Cmd on macOS).
    Command,
    /// `Control`: the Control key on every platform.
    Control,
    Shift,
    Alt,
}

/// The modifier words, longest first where one starts another.
const MODS: &[(&str, Mod)] = &[
    ("Control", Mod::Control),
    ("Ctrl", Mod::Command),
    ("Shift", Mod::Shift),
    ("Maj", Mod::Shift),
    ("Alt", Mod::Alt),
];

/// Whether `os` names keys with the Apple symbols.
pub fn is_mac(os: OperatingSystem) -> bool {
    matches!(os, OperatingSystem::Mac | OperatingSystem::IOS)
}

/// `text` (one chord, a list of keys or a sentence) with its chords in `os`'s names: on macOS
/// `Ctrl+Shift+P` reads `⇧⌘P` and a lone modifier word (`Shift: 10 pixels`) its symbol; elsewhere
/// the text is unchanged except `Control`, which reads `Ctrl`.
pub fn label(text: &str, os: OperatingSystem) -> String {
    let mac = is_mac(os);
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    let mut prev: Option<char> = None;
    while let Some(c) = rest.chars().next() {
        if prev.is_none_or(|p| !p.is_alphanumeric())
            && let Some((len, shown)) = chord_at(rest, mac)
        {
            prev = rest.get(..len).and_then(|s| s.chars().last());
            out.push_str(&shown);
            rest = rest.get(len..).unwrap_or("");
            continue;
        }
        out.push(c);
        prev = Some(c);
        rest = rest.get(c.len_utf8()..).unwrap_or("");
    }
    out
}

/// The chord (or lone modifier word, on macOS) at the start of `s`: its length in bytes and how
/// it reads. `None` when `s` does not start with one.
fn chord_at(s: &str, mac: bool) -> Option<(usize, String)> {
    let mut mods: Vec<(&str, Mod)> = Vec::new();
    let mut pos = 0usize;
    loop {
        let here = s.get(pos..)?;
        let Some(&(word, m)) = MODS.iter().find(|(w, _)| here.starts_with(w)) else {
            break;
        };
        let after = pos.checked_add(word.len())?;
        match s.get(after..)?.chars().next() {
            Some('+') => {
                mods.push((word, m));
                pos = after.checked_add(1)?;
            }
            // a lone modifier word: its symbol on macOS (not `Control`, also an English word)
            next if mods.is_empty() && next.is_none_or(|c| !c.is_alphanumeric()) => {
                return (mac && m != Mod::Control).then(|| (after, symbols(&[m]).to_string()));
            }
            _ => break,
        }
    }
    if mods.is_empty() {
        return None;
    }
    // the key: one character, and the rest of its word when it is a letter or digit (`F10`,
    // `Enter`, `click`, `/`)
    let here = s.get(pos..)?;
    let first = here.chars().next().filter(|c| !c.is_whitespace())?;
    let key_len = if first.is_alphanumeric() {
        here.char_indices()
            .find(|(_, c)| !c.is_alphanumeric())
            .map_or(here.len(), |(i, _)| i)
    } else {
        first.len_utf8()
    };
    let key = here.get(..key_len)?;
    let len = pos.checked_add(key_len)?;
    let shown = if mac {
        let flags: Vec<Mod> = mods.iter().map(|(_, m)| *m).collect();
        format!("{}{key}", symbols(&flags))
    } else {
        let mut v: Vec<&str> = mods
            .iter()
            .map(|(w, m)| if *m == Mod::Control { "Ctrl" } else { w })
            .collect();
        v.push(key);
        v.join("+")
    };
    Some((len, shown))
}

/// The macOS symbols of `mods`, in the system's order: Control, Option, Shift, Command.
fn symbols(mods: &[Mod]) -> String {
    [
        (Mod::Control, "⌃"),
        (Mod::Alt, "⌥"),
        (Mod::Shift, "⇧"),
        (Mod::Command, "⌘"),
    ]
    .iter()
    .filter(|(m, _)| mods.contains(m))
    .map(|(_, s)| *s)
    .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const WIN: OperatingSystem = OperatingSystem::Windows;
    const MAC: OperatingSystem = OperatingSystem::Mac;

    #[test]
    fn the_same_chord_reads_in_each_platforms_names() {
        assert_eq!(label("Ctrl+Shift+P", WIN), "Ctrl+Shift+P");
        assert_eq!(label("Ctrl+Shift+P", MAC), "⇧⌘P");
        assert_eq!(label("Ctrl+Shift+P", OperatingSystem::Nix), "Ctrl+Shift+P");
        // macOS's order whatever the written one; Control is the Control key
        assert_eq!(label("Shift+Alt+Ctrl+Control+K", MAC), "⌃⌥⇧⌘K");
        assert_eq!(label("Control+Shift+Tab", MAC), "⌃⇧Tab");
        assert_eq!(label("Control+Tab", WIN), "Ctrl+Tab");
        assert_eq!(label("Alt+Shift+1", MAC), "⌥⇧1");
        assert_eq!(label("Ctrl+/", MAC), "⌘/");
        assert_eq!(label("Shift+?", MAC), "⇧?");
        assert_eq!(label("F5", MAC), "F5");
    }

    #[test]
    fn chords_inside_sentences_are_swapped_and_the_rest_kept() {
        let en = "Run the query (Ctrl+Enter, F5); Ctrl+click adds, Shift: 10 pixels";
        assert_eq!(label(en, WIN), en);
        assert_eq!(
            label(en, MAC),
            "Run the query (⌘Enter, F5); ⌘click adds, ⇧: 10 pixels"
        );
        let fr = "Palette de commandes (Ctrl+Maj+P), Ctrl+Entrée, Alt, F10";
        assert_eq!(label(fr, WIN), fr);
        assert_eq!(label(fr, MAC), "Palette de commandes (⇧⌘P), ⌘Entrée, ⌥, F10");
        // words that only start like a modifier, and a lone `Control`, stay
        assert_eq!(
            label("Shifted Altitude Majority", MAC),
            "Shifted Altitude Majority"
        );
        assert_eq!(label("Ctrl+", MAC), "Ctrl+");
        assert_eq!(label("Control the Ctrl", MAC), "Control the ⌘");
        assert_eq!(label("Ctrl+ x", MAC), "Ctrl+ x");
        assert_eq!(label("xCtrl+C", MAC), "xCtrl+C");
        assert_eq!(label("", MAC), "");
    }
}
