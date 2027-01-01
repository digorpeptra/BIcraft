//! Why no window opens, said where the user looks (docs/dev/interface.md, "Linux and the AppImage", G163).
//!
//! Role: display error (ui)
//!
//! Started from a terminal, the app says it there. Started from a menu, a file manager or the Finder, nobody
//! reads what it prints: a box of the system says it instead. There is no window of ours to draw it in, so on
//! Linux the desktop's own programs show it, else a notification of the session.

/// Says `text` on standard error, and in a box when nobody reads that. `asked_by_program`: the start came
/// with a control channel, whose caller reads standard error and closes no box.
pub fn say(text: &str, asked_by_program: bool) {
    eprintln!("bicraft: {text}");
    if !asked_by_program && unread() {
        show(text);
    }
}

/// Whether nobody reads what this process prints: no terminal is at any of its three ends, and no other
/// program reads standard error through a pipe.
#[cfg(unix)]
fn unread() -> bool {
    use std::io::IsTerminal as _;
    use std::os::unix::fs::FileTypeExt as _;
    let terminal =
        std::io::stdin().is_terminal() || std::io::stdout().is_terminal() || std::io::stderr().is_terminal();
    let piped = std::fs::metadata("/dev/fd/2").is_ok_and(|m| m.file_type().is_fifo());
    !terminal && !piped
}

/// A Windows program of the graphical kind has a standard error only when its starter gave it one.
#[cfg(windows)]
fn unread() -> bool {
    use std::os::windows::io::AsRawHandle as _;
    std::io::stderr().as_raw_handle().is_null()
}

#[cfg(not(any(unix, windows)))]
fn unread() -> bool {
    false
}

#[cfg(any(windows, target_os = "macos"))]
fn show(text: &str) {
    rfd::MessageDialog::new()
        .set_level(rfd::MessageLevel::Error)
        .set_title("BIcraft")
        .set_description(text)
        .show();
}

#[cfg(target_os = "linux")]
fn show(text: &str) {
    let var = |name: &str| std::env::var(name).unwrap_or_default();
    if crate::window_libs::session(|n| std::env::var(n).ok()).is_none() {
        return;
    }
    if !boxes(text, &var("XDG_CURRENT_DESKTOP")).iter().any(|b| shown(b)) {
        notify(text);
    }
}

#[cfg(not(any(target_os = "linux", windows, target_os = "macos")))]
fn show(_: &str) {}

/// The programs that show `text` in a box, the one of `desktop` (`XDG_CURRENT_DESKTOP`) first, each with its
/// arguments: KDE's, GNOME's, and the one of X11 itself.
#[cfg(any(target_os = "linux", test))]
fn boxes(text: &str, desktop: &str) -> Vec<Vec<String>> {
    let own = |words: &[&str]| words.iter().map(|w| (*w).to_owned()).collect::<Vec<String>>();
    let mut all = vec![
        // (the text as it is: both read marks such as `<b>` in it otherwise)
        own(&[
            "zenity",
            "--error",
            "--title=BIcraft",
            "--no-markup",
            "--width=560",
        ]),
        own(&["kdialog", "--title", "BIcraft", "--error"]),
        own(&["xmessage", "-center", "-title", "BIcraft"]),
    ];
    let [zenity, kdialog, xmessage] = all.as_mut_slice() else {
        return all;
    };
    zenity.push(format!("--text={text}"));
    kdialog.push(escaped(text).replace('\n', "<br>"));
    xmessage.push(text.to_owned());
    if desktop.split(':').any(|d| d.eq_ignore_ascii_case("KDE")) {
        all.swap(0, 1);
    }
    all
}

/// `text` where `<` and `&` start a mark.
#[cfg(any(target_os = "linux", test))]
fn escaped(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

/// Runs `command` until its box is closed; false when it is not there or showed nothing. A box closed
/// without its button also ends in failure, but not at once.
#[cfg(any(target_os = "linux", all(test, unix)))]
fn shown(command: &[String]) -> bool {
    use std::process::{Command, Stdio};
    use std::time::{Duration, Instant};
    let Some((program, args)) = command.split_first() else {
        return false;
    };
    let begun = Instant::now();
    let ended = Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
    ended.is_ok_and(|s| s.success() || begun.elapsed() > Duration::from_secs(1))
}

/// The session's own notification, which stays until it is closed.
#[cfg(target_os = "linux")]
fn notify(text: &str) {
    use std::collections::HashMap;
    let Ok(bus) = zbus::blocking::Connection::session() else {
        return;
    };
    let none: HashMap<&str, zbus::zvariant::Value<'_>> = HashMap::new();
    let actions: [&str; 0] = [];
    let _ = bus.call_method(
        Some("org.freedesktop.Notifications"),
        "/org/freedesktop/Notifications",
        Some("org.freedesktop.Notifications"),
        "Notify",
        &(
            "BIcraft",
            0u32,
            crate::register::DESKTOP_ID,
            "BIcraft",
            escaped(text),
            actions.as_slice(),
            none,
            0i32,
        ),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_desktop_has_its_own_box_first_and_the_text_is_not_read_as_marks() {
        let text = "this system lacks: libX<11>.so & co\nInstall it";
        let first = |desktop| boxes(text, desktop).swap_remove(0);
        assert_eq!(first("ubuntu:GNOME")[0], "zenity");
        assert_eq!(first("KDE")[0], "kdialog");
        assert!(
            first("KDE")
                .last()
                .unwrap()
                .contains("libX&lt;11&gt;.so &amp; co<br>")
        );
        // the three of them carry the whole of it
        for b in boxes(text, "") {
            let said = b.last().unwrap();
            assert!(said.contains("lacks") && said.contains("Install it"), "{said}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_program_that_is_absent_or_fails_at_once_showed_nothing() {
        let run = |words: &[&str]| shown(&words.iter().map(|w| (*w).to_owned()).collect::<Vec<_>>());
        assert!(run(&["true"]));
        assert!(!run(&["false"]) && !run(&["bicraft-no-such-program"]));
        // closed by its corner: a failure, but it was seen
        assert!(run(&["sh", "-c", "sleep 1.2; exit 1"]));
    }
}
