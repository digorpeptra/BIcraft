//! Linux: the libraries the window needs, looked for before it opens (docs/dev/interface.md, "Linux and the
//! AppImage", G260).
//!
//! Role: check ui (cli)
//!
//! winit loads its X11, Wayland and keyboard libraries by name while the window opens, and panics
//! when libxkbcommon, libxkbcommon-x11 or libwayland-egl is missing. [`check`] loads the same
//! ones first, through the same crates (so once), and says which packages to install. The AppImage
//! carries most of them: there [`exec_bundled`] starts the copy of the app that uses those.

/// A library the window cannot do without, with the package that has it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Library {
    pub soname: &'static str,
    debian: &'static str,
    fedora: &'static str,
    arch: &'static str,
}

const fn library(
    soname: &'static str,
    debian: &'static str,
    fedora: &'static str,
    arch: &'static str,
) -> Library {
    Library {
        soname,
        debian,
        fedora,
        arch,
    }
}

const XKBCOMMON: Library = library(
    "libxkbcommon.so.0",
    "libxkbcommon0",
    "libxkbcommon",
    "libxkbcommon",
);
const WAYLAND_CLIENT: Library = library(
    "libwayland-client.so.0",
    "libwayland-client0",
    "libwayland-client",
    "wayland",
);
const WAYLAND_EGL: Library = library(
    "libwayland-egl.so.1",
    "libwayland-egl1",
    "libwayland-egl",
    "wayland",
);

/// What an X11 window needs. libxcb comes with libX11, which is linked to it.
const X11: [Library; 6] = [
    library("libX11.so.6", "libx11-6", "libX11", "libx11"),
    library("libX11-xcb.so.1", "libx11-xcb1", "libX11-xcb", "libx11"),
    library("libXcursor.so.1", "libxcursor1", "libXcursor", "libxcursor"),
    library("libXi.so.6", "libxi6", "libXi", "libxi"),
    XKBCOMMON,
    library(
        "libxkbcommon-x11.so.0",
        "libxkbcommon-x11-0",
        "libxkbcommon-x11",
        "libxkbcommon-x11",
    ),
];

/// The kind of session winit opens its window in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Session {
    Wayland,
    X11,
}

/// winit's choice, from the values of `WAYLAND_DISPLAY`, `WAYLAND_SOCKET` and `DISPLAY`: Wayland
/// first, an empty variable counting as unset; `None` when there is no session.
pub fn session(var: impl Fn(&str) -> Option<String>) -> Option<Session> {
    let set = |name| var(name).is_some_and(|v| !v.is_empty());
    if set("WAYLAND_DISPLAY") || set("WAYLAND_SOCKET") {
        Some(Session::Wayland)
    } else if set("DISPLAY") {
        Some(Session::X11)
    } else {
        None
    }
}

/// The libraries of `session` that `loads` refuses. libwayland-egl serves OpenGL only (`gl`).
pub fn missing(session: Session, gl: bool, loads: impl Fn(&str) -> bool) -> Vec<Library> {
    let mut needed = match session {
        Session::X11 => X11.to_vec(),
        Session::Wayland => vec![WAYLAND_CLIENT, XKBCOMMON],
    };
    if session == Session::Wayland && gl {
        needed.push(WAYLAND_EGL);
    }
    needed.retain(|l| !loads(l.soname));
    needed
}

/// What to tell the user about the `missing` libraries: each by name, then the packages.
pub fn message(missing: &[Library]) -> String {
    let list = |of: fn(&Library) -> &'static str| {
        let mut names: Vec<&str> = Vec::new();
        for name in missing.iter().map(of) {
            if !names.contains(&name) {
                names.push(name);
            }
        }
        names.join(" ")
    };
    format!(
        "the window cannot open, this system lacks: {}\n\
         Install the packages that have them, then start bicraft again:\n\
         \x20 Debian, Ubuntu:  sudo apt install {}\n\
         \x20 Fedora:          sudo dnf install {}\n\
         \x20 Arch Linux:      sudo pacman -S {}\n\
         bicraft-cli needs none of them.",
        list(|l| l.soname),
        list(|l| l.debian),
        list(|l| l.fedora),
        list(|l| l.arch),
    )
}

/// Why no window opens when winit could not start (`error`, its text): no graphical session, or
/// one that does not answer. `var` reads the variables that name the session.
pub fn no_window(error: &str, var: impl Fn(&str) -> Option<String>) -> String {
    let set = |name: &str| var(name).filter(|v| !v.is_empty());
    let named = |names: &[&str]| {
        let found = names.iter().find_map(|n| Some(format!("{n}={}", set(n)?)));
        found.unwrap_or_default()
    };
    // winit says "os error at FILE.rs:LINE: cause", a path of the machine that built it
    let cause = error
        .split_once(".rs:")
        .and_then(|(_, rest)| rest.split_once(": "))
        .map_or(error, |(_, cause)| cause);
    match session(&var) {
        None => "the window cannot open: there is no graphical session (WAYLAND_DISPLAY and DISPLAY are not set).\n\
                 Start bicraft from a desktop session, or draw its window to a picture: bicraft FILE --render OUT.png\n\
                 bicraft-cli needs no display."
            .to_owned(),
        Some(Session::X11) => format!(
            "the window cannot open: the X11 session {} does not answer ({cause})",
            named(&["DISPLAY"])
        ),
        Some(Session::Wayland) => {
            let mut text = format!(
                "the window cannot open: the Wayland session {} does not answer ({cause})",
                named(&["WAYLAND_DISPLAY", "WAYLAND_SOCKET"])
            );
            if set("DISPLAY").is_some() {
                text.push_str("\nTo use the X11 session instead: env -u WAYLAND_DISPLAY -u WAYLAND_SOCKET bicraft");
            }
            text
        }
    }
}

/// What to add when the window found no way to draw: the drivers are the system's.
pub const GRAPHICS_HINT: &str = "\
the window needs a Vulkan or OpenGL (EGL) driver. Mesa's, also for a machine with no graphics card:
  Debian, Ubuntu:  sudo apt install libegl1 libgl1-mesa-dri mesa-vulkan-drivers
  Fedora:          sudo dnf install libglvnd-egl mesa-dri-drivers mesa-vulkan-drivers
  Arch Linux:      sudo pacman -S libglvnd mesa vulkan-swrast";

/// The AppImage's copy of the app that finds the bundled libraries, from the folder of
/// `usr/bin/bicraft` (`APP` of xtask/src/dist/libs.rs). Nothing is there in the archive, nor seen
/// from that copy itself, so it starts at most once.
#[cfg(target_os = "linux")]
const BUNDLED_APP: &str = "../lib/bicraft/bin/bicraft";

/// Replaces this process with the app that uses the bundled libraries, with the same arguments;
/// returns only when there is none or it cannot start.
#[cfg(target_os = "linux")]
pub fn exec_bundled() {
    use std::os::unix::process::CommandExt as _;
    let Some(app) = std::env::current_exe()
        .ok()
        .and_then(|exe| Some(exe.parent()?.join(BUNDLED_APP)))
        .filter(|app| app.is_file())
    else {
        return;
    };
    let mut c = std::process::Command::new(&app);
    c.args(std::env::args_os().skip(1));
    // the bundled libxkbcommon reads no layout from a file (X11 and Wayland send theirs) but
    // refuses to start without its data folder: any folder does where xkb-data is missing
    let data = std::env::var_os("XKB_CONFIG_ROOT").unwrap_or_else(|| "/usr/share/X11/xkb".into());
    if !std::path::Path::new(&data).is_dir()
        && let Some(dir) = app.parent()
    {
        c.env("XKB_CONFIG_ROOT", dir);
    }
    let e = c.exec();
    eprintln!("bicraft: {}: {e}", app.display());
}

/// Err, with [`message`], when the window of this session (drawn with OpenGL when `gl`) lacks a
/// library. Ok without a session: winit says so itself.
#[cfg(target_os = "linux")]
pub fn check(gl: bool) -> Result<(), String> {
    let Some(session) = session(|name| std::env::var(name).ok()) else {
        return Ok(());
    };
    let missing = missing(session, gl, loads);
    if missing.is_empty() {
        Ok(())
    } else {
        Err(message(&missing))
    }
}

/// Whether a Wayland window can be drawn with OpenGL. wgpu's OpenGL backend panics without
/// libwayland-egl, so it is left out then. True in an X11 session.
#[cfg(target_os = "linux")]
pub fn opengl_loads() -> bool {
    session(|name| std::env::var(name).ok()) != Some(Session::Wayland) || loads(WAYLAND_EGL.soname)
}

/// Whether the library `soname` loads, asked of the crate winit loads it with.
#[cfg(target_os = "linux")]
fn loads(soname: &str) -> bool {
    match soname {
        "libX11.so.6" => x11_dl::xlib::Xlib::open().is_ok(),
        "libX11-xcb.so.1" => x11_dl::xlib_xcb::Xlib_xcb::open().is_ok(),
        "libXcursor.so.1" => x11_dl::xcursor::Xcursor::open().is_ok(),
        "libXi.so.6" => x11_dl::xinput2::XInput2::open().is_ok(),
        "libxkbcommon.so.0" => {
            xkbcommon_dl::xkbcommon_option().is_some() && xkbcommon_dl::xkbcommon_compose_option().is_some()
        }
        "libxkbcommon-x11.so.0" => xkbcommon_dl::x11::xkbcommon_x11_option().is_some(),
        "libwayland-client.so.0" => wayland_sys::client::is_lib_available(),
        "libwayland-egl.so.1" => wayland_sys::egl::is_lib_available(),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_session_is_the_one_winit_picks() {
        let of = |vars: &[(&str, &str)]| {
            session(|name| {
                vars.iter()
                    .find(|(n, _)| *n == name)
                    .map(|(_, v)| (*v).to_owned())
            })
        };
        assert_eq!(of(&[]), None);
        assert_eq!(of(&[("DISPLAY", ":0")]), Some(Session::X11));
        assert_eq!(
            of(&[("DISPLAY", ":0"), ("WAYLAND_DISPLAY", "wayland-0")]),
            Some(Session::Wayland)
        );
        assert_eq!(
            of(&[("DISPLAY", ":0"), ("WAYLAND_DISPLAY", "")]),
            Some(Session::X11)
        );
        assert_eq!(of(&[("WAYLAND_SOCKET", "5")]), Some(Session::Wayland));
    }

    #[test]
    fn a_missing_library_is_named_with_its_packages() {
        // the public report: an Ubuntu with X11 but no libxkbcommon-x11
        let lacks = |name: &'static str| move |soname: &str| soname != name;
        let m = missing(Session::X11, false, lacks("libxkbcommon-x11.so.0"));
        let text = message(&m);
        for part in [
            "lacks: libxkbcommon-x11.so.0\n",
            "apt install libxkbcommon-x11-0\n",
            "dnf install libxkbcommon-x11\n",
            "pacman -S libxkbcommon-x11\n",
        ] {
            assert!(text.contains(part), "{part:?} in {text}");
        }
        assert!(missing(Session::X11, true, |_| true).is_empty());
        // one Arch package has both libX11 libraries: named once
        let text = message(&missing(Session::X11, false, |s| !s.starts_with("libX11")));
        assert!(text.contains("pacman -S libx11\n"), "{text}");
        // and so are the two Wayland ones, though libxkbcommon comes between them
        let text = message(&missing(Session::Wayland, true, |_| false));
        assert!(text.contains("pacman -S wayland libxkbcommon\n"), "{text}");
        // a Wayland window needs no X11 library, and libwayland-egl for OpenGL only
        assert!(missing(Session::Wayland, true, |s| !s.starts_with("libX")).is_empty());
        let egl = lacks("libwayland-egl.so.1");
        assert!(missing(Session::Wayland, false, egl).is_empty());
        assert_eq!(missing(Session::Wayland, true, egl), [WAYLAND_EGL]);
    }
    #[test]
    fn a_session_that_does_not_answer_is_named_without_the_builders_paths() {
        let said = |vars: &[(&str, &str)]| {
            no_window(
                "winit EventLoopError: os error at /build/winit/src/mod.rs:788: Failed to open connection",
                |name| {
                    vars.iter()
                        .find(|(n, _)| *n == name)
                        .map(|(_, v)| (*v).to_owned())
                },
            )
        };
        let none = said(&[]);
        assert!(
            none.contains("no graphical session") && none.contains("--render"),
            "{none}"
        );
        let x11 = said(&[("DISPLAY", ":77"), ("WAYLAND_DISPLAY", "")]);
        assert!(x11.contains("DISPLAY=:77 ") && x11.contains("(Failed to open connection)"));
        let wayland = said(&[("WAYLAND_DISPLAY", "wayland-9")]);
        assert!(wayland.contains("WAYLAND_DISPLAY=wayland-9 ") && !wayland.contains("X11"));
        // an X11 session next to it is offered
        assert!(said(&[("WAYLAND_DISPLAY", "wayland-9"), ("DISPLAY", ":0")]).contains("X11"));
        for text in [none, x11, wayland] {
            assert!(!text.contains("/build/"), "{text}");
        }
    }
}
