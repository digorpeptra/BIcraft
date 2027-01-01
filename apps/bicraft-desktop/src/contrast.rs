//! The operating system's high-contrast setting, read at start and watched while the app runs:
//! when it is on at start, a window without a theme preference starts in the high-contrast
//! theme with the report pages in high contrast
//! ([`bicraft_ui::shell::Shell::system_high_contrast`]); when it changes while the app runs, the
//! window follows ([`bicraft_ui::shell::Shell::system_contrast`], [`watch`]; docs/dev/interface.md,
//! "High contrast asked by the system").
//!
//! Windows keeps the setting of Settings › Accessibility › Contrast themes in the per-user value
//! `HKCU\Control Panel\Accessibility\HighContrast` `Flags`, a decimal number whose bit 0 is the
//! "on" flag of the `HIGHCONTRAST` structure (`HCF_HIGHCONTRASTON`, Win32 documentation); it is
//! read with the safe API of `windows-registry`. Linux: winit and eframe expose light and dark
//! only, so the setting is the XDG desktop portal's `org.freedesktop.appearance` `contrast`
//! (the Settings interface of the portal documentation: 1 asks for higher contrast), read over
//! the session bus with `zbus` (already in the Linux build through AccessKit); without a portal
//! or that key it reads as off. macOS: "Increase contrast" of System Settings › Accessibility › Display, which
//! AppKit tells every application (`accessibilityDisplayShouldIncreaseContrast` of `NSWorkspace`).

use std::sync::Arc;
use std::time::Duration;

/// How often [`watch`] reads the setting again.
const POLL: Duration = Duration::from_secs(2);

/// The registry key and value that hold the Windows high-contrast flags.
#[cfg(windows)]
const KEY: &str = r"Control Panel\Accessibility\HighContrast";
#[cfg(windows)]
const VALUE: &str = "Flags";

/// Whether the system asks for high contrast (false when the setting is missing or unreadable,
/// and on other systems).
pub fn system_high_contrast() -> bool {
    Reader::default().read()
}

/// Reads the setting; on Linux it keeps its session-bus connection between reads.
#[derive(Default)]
struct Reader {
    #[cfg(target_os = "linux")]
    bus: Option<zbus::blocking::Connection>,
}

impl Reader {
    #[cfg(windows)]
    fn read(&mut self) -> bool {
        windows_registry::CURRENT_USER
            .open(KEY)
            .and_then(|k| k.get_string(VALUE))
            .is_ok_and(|flags| flags_on(&flags))
    }

    #[cfg(target_os = "linux")]
    fn read(&mut self) -> bool {
        if self.bus.is_none() {
            self.bus = zbus::blocking::Connection::session().ok();
        }
        let Some(bus) = &self.bus else {
            return false;
        };
        let ask = |method: &str| {
            bus.call_method(
                Some("org.freedesktop.portal.Desktop"),
                "/org/freedesktop/portal/desktop",
                Some("org.freedesktop.portal.Settings"),
                method,
                &("org.freedesktop.appearance", "contrast"),
            )
        };
        // the first version of the interface has `Read` alone, whose value is in one more variant
        let reply = match ask("ReadOne") {
            Err(zbus::Error::MethodError(..)) => ask("Read"),
            r => r,
        };
        match reply {
            Ok(m) => m
                .body()
                .deserialize::<zbus::zvariant::OwnedValue>()
                .ok()
                .and_then(|v| portal_u32(&v))
                .is_some_and(portal_on),
            Err(zbus::Error::MethodError(..)) => false,
            // the bus went away: connect again at the next read
            Err(_) => {
                self.bus = None;
                false
            }
        }
    }

    #[cfg(target_os = "macos")]
    fn read(&mut self) -> bool {
        objc2_app_kit::NSWorkspace::sharedWorkspace().accessibilityDisplayShouldIncreaseContrast()
    }

    #[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
    fn read(&mut self) -> bool {
        false
    }
}

/// The number a portal setting holds, inside any variants around it.
#[cfg(target_os = "linux")]
fn portal_u32(v: &zbus::zvariant::Value<'_>) -> Option<u32> {
    let mut v = v;
    for _ in 0..4 {
        match v {
            zbus::zvariant::Value::U32(n) => return Some(*n),
            zbus::zvariant::Value::Value(inner) => v = inner.as_ref(),
            _ => return None,
        }
    }
    None
}

/// Whether the portal's `contrast` value asks for high contrast (1; 0 is no preference, and
/// anything else is not a known value).
pub fn portal_on(contrast: u32) -> bool {
    contrast == 1
}

/// Whether the `Flags` text (a decimal number) has the high-contrast "on" bit; anything that is
/// not a number reads as off.
pub fn flags_on(flags: &str) -> bool {
    flags.trim().parse::<u32>().is_ok_and(|f| f & 1 == 1)
}

/// Watches the setting while the app runs, from `start` (its value at start): a thread reads it
/// every [`POLL`] and, when it changed, calls `notify` (a repaint, so the window follows at
/// once). The closure returned gives the new setting once, at the next frame
/// ([`bicraft_ui::shell::Shell::system_contrast`]); it never gives anything when the thread
/// cannot start.
pub fn watch(start: bool, notify: Arc<dyn Fn() + Send + Sync>) -> Box<dyn FnMut() -> Option<bool>> {
    watch_with(start, notify, POLL, || {
        let mut reader = Reader::default();
        move || reader.read()
    })
}

/// [`watch`] reading with what `make` returns (made on the thread), every `every`.
fn watch_with<R: FnMut() -> bool>(
    start: bool,
    notify: Arc<dyn Fn() + Send + Sync>,
    every: Duration,
    make: impl FnOnce() -> R + Send + 'static,
) -> Box<dyn FnMut() -> Option<bool>> {
    let (tx, rx) = std::sync::mpsc::channel::<bool>();
    let spawned = bicraft_env::threads::let_go(
        std::thread::Builder::new().name("bicraft-contrast".into()),
        move || {
            let mut read = make();
            let mut last = start;
            loop {
                std::thread::sleep(every);
                let now = read();
                if now != last {
                    last = now;
                    // the window is gone: stop
                    if tx.send(now).is_err() {
                        return;
                    }
                    notify();
                }
            }
        },
    );
    if spawned.is_err() {
        return Box::new(|| None);
    }
    Box::new(move || rx.try_iter().last())
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::{Duration, Instant};

    use super::{flags_on, portal_on, watch_with};

    /// Only the "on" bit counts (126, the value read on Windows 11 with high contrast off, is off;
    /// the same with bit 0 set is on); a missing or garbled value never turns it on.
    #[test]
    fn the_on_bit_turns_high_contrast_on() {
        assert!(flags_on("127") && flags_on(" 1 "));
        assert!(!flags_on("126") && !flags_on("0"));
        assert!(!flags_on("") && !flags_on("on") && !flags_on("-1") && !flags_on("99999999999"));
    }

    /// The portal's values: 1 asks for high contrast, 0 (no preference) and unknown values do
    /// not.
    #[test]
    fn the_portal_asks_with_one() {
        assert!(portal_on(1));
        assert!(!portal_on(0) && !portal_on(2) && !portal_on(u32::MAX));
    }

    /// A portal on a bus of the test's own: the interface's second version, and its first, which has no
    /// `ReadOne`. `contrast`: what its key holds; none, the portal has no such key.
    #[cfg(target_os = "linux")]
    mod portal {
        use std::os::unix::net::UnixStream;

        use zbus::blocking::{Connection, connection::Builder};
        use zbus::fdo::{Error, Result};
        use zbus::zvariant::{OwnedValue, Value};

        fn value(namespace: &str, key: &str, contrast: Option<u32>) -> Result<Value<'static>> {
            let asked = (namespace, key) == ("org.freedesktop.appearance", "contrast");
            match contrast.filter(|_| asked) {
                Some(n) => Ok(Value::U32(n)),
                None => Err(Error::Failed("Requested setting not found".into())),
            }
        }

        fn owned(v: Value<'static>) -> Result<OwnedValue> {
            OwnedValue::try_from(v).map_err(|e| Error::Failed(e.to_string()))
        }

        pub struct Second(pub Option<u32>);

        #[zbus::interface(name = "org.freedesktop.portal.Settings")]
        impl Second {
            fn read_one(&self, namespace: &str, key: &str) -> Result<OwnedValue> {
                owned(value(namespace, key, self.0)?)
            }
        }

        pub struct First(pub Option<u32>);

        #[zbus::interface(name = "org.freedesktop.portal.Settings")]
        impl First {
            fn read(&self, namespace: &str, key: &str) -> Result<OwnedValue> {
                owned(Value::Value(Box::new(value(namespace, key, self.0)?)))
            }
        }

        /// The portal's end, to keep, and the app's.
        pub fn with(portal: impl zbus::object_server::Interface) -> (Connection, Connection) {
            let (ours, theirs) = UnixStream::pair().unwrap();
            let served = std::thread::spawn(move || {
                let b = Builder::async_io_unix_stream(theirs).server(zbus::Guid::generate());
                let b = b.unwrap().p2p();
                b.serve_at("/org/freedesktop/portal/desktop", portal)
                    .unwrap()
                    .build()
                    .unwrap()
            });
            let app = Builder::async_io_unix_stream(ours).p2p().build().unwrap();
            (served.join().unwrap(), app)
        }
    }

    /// The setting read from a portal as a desktop gives it, whichever version of the interface it has.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_portal_tells_its_contrast() {
        use portal::{First, Second, with};
        let read = |(_portal, app)| super::Reader { bus: Some(app) }.read();
        assert!(read(with(Second(Some(1)))));
        assert!(!read(with(Second(Some(0)))));
        assert!(!read(with(Second(None))));
        assert!(read(with(First(Some(1)))));
        assert!(!read(with(First(Some(0)))));
        assert!(!read(with(First(None))));
    }

    /// A change of the setting while the app runs reaches the window once, with a repaint; a
    /// setting that stays as it started gives nothing.
    #[test]
    fn a_change_is_given_once_with_a_repaint() {
        let repaints = Arc::new(AtomicUsize::new(0));
        let r = Arc::clone(&repaints);
        let reads = Arc::new(AtomicUsize::new(0));
        let n = Arc::clone(&reads);
        // off for the first reads, then on
        let mut next = watch_with(
            false,
            Arc::new(move || {
                r.fetch_add(1, Ordering::SeqCst);
            }),
            Duration::from_millis(5),
            move || move || n.fetch_add(1, Ordering::SeqCst) >= 3,
        );
        let deadline = Instant::now() + Duration::from_secs(10);
        let mut seen = Vec::new();
        while Instant::now() < deadline && seen.is_empty() {
            seen.extend(next());
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(seen, vec![true]);
        // read again since, still on: nothing more
        let at = reads.load(Ordering::SeqCst);
        while reads.load(Ordering::SeqCst) < at + 3 && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(next(), None);
        assert_eq!(repaints.load(Ordering::SeqCst), 1);
    }
}
