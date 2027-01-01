//! The native file dialogs without a modal loop (docs/dev/interface.md, "File dialogs"): each is rfd's
//! asynchronous dialog (on macOS a sheet on the window; on Windows and Linux a dialog run on a
//! thread of rfd's), polled on the window's thread at each frame, whose answer goes to the UI's
//! slot when it arrives, waking the window. A modal loop run from the UI's frame, inside winit's
//! event handler, re-entered winit on macOS and aborted the app (public issue #29).
//! Role: schedule dialog path (ui)

use std::cell::RefCell;
use std::future::Future;
use std::rc::Rc;
use std::sync::Arc;
use std::task::{Context, Poll, Wake, Waker};

use bicraft_ui::shell::Slot;

/// A dialog in flight, polled with the window's waker: true once its answer is delivered.
type Running = Box<dyn FnMut(&mut Context<'_>) -> bool>;

/// The dialogs in flight and the window to wake when one answers.
#[derive(Default)]
pub struct Dialogs {
    ctx: Option<egui::Context>,
    running: Vec<Running>,
}

/// The dialogs, shared by the shell's pickers and its per-frame poll.
pub type Shared = Rc<RefCell<Dialogs>>;

/// Wakes the window: its next frame polls the dialogs again.
struct Repaint(egui::Context);

impl Wake for Repaint {
    fn wake(self: Arc<Self>) {
        self.0.request_repaint();
    }

    fn wake_by_ref(self: &Arc<Self>) {
        self.0.request_repaint();
    }
}

fn waker(ctx: &egui::Context) -> Waker {
    Waker::from(Arc::new(Repaint(ctx.clone())))
}

/// Tracks `dialog`, already shown or shown when first polled: its answer, through `map`, goes
/// to `slot` when it arrives. Polled once at once, so the window is woken when it answers.
pub fn start<T: 'static, R: 'static>(
    dialogs: &Shared,
    dialog: impl Future<Output = T> + 'static,
    slot: Slot<R>,
    map: impl FnOnce(T) -> R + 'static,
) {
    let mut dialog = Box::pin(dialog);
    let mut map = Some(map);
    let mut run: Running = Box::new(move |cx| match dialog.as_mut().poll(cx) {
        Poll::Ready(v) => {
            if let (Some(map), Ok(mut s)) = (map.take(), slot.try_borrow_mut()) {
                *s = Some(map(v));
            }
            true
        }
        Poll::Pending => false,
    });
    let Ok(mut d) = dialogs.try_borrow_mut() else {
        return;
    };
    if let Some(ctx) = &d.ctx {
        let w = waker(ctx);
        if run(&mut Context::from_waker(&w)) {
            return;
        }
    }
    d.running.push(run);
}

/// Polls the dialogs in flight, delivering the answers that arrived; every frame.
pub fn poll(dialogs: &Shared, ctx: &egui::Context) {
    let Ok(mut d) = dialogs.try_borrow_mut() else {
        return;
    };
    d.ctx = Some(ctx.clone());
    let w = waker(ctx);
    let mut cx = Context::from_waker(&w);
    d.running.retain_mut(|run| !run(&mut cx));
}

/// The portal's interface for file dialogs.
#[cfg(target_os = "linux")]
const CHOOSER: &str = "org.freedesktop.portal.FileChooser";

/// How long the desktop's portal is waited for before it is taken to be there.
#[cfg(target_os = "linux")]
const PORTAL_WAIT: std::time::Duration = std::time::Duration::from_secs(3);

/// Whether something on this desktop can open a file dialog, as rfd looks for it: the portal's file chooser, which
/// the portal offers only when a program behind it has one, else `zenity`. Without either, rfd answers at once as if
/// the user had cancelled.
#[cfg(target_os = "linux")]
pub fn any() -> bool {
    let (tell, told) = std::sync::mpsc::channel();
    let asked = std::thread::Builder::new()
        .name("bicraft-portal".into())
        .spawn(move || {
            let chooser = zbus::blocking::Connection::session().and_then(|bus| {
                bus.call_method(
                    Some("org.freedesktop.portal.Desktop"),
                    "/org/freedesktop/portal/desktop",
                    Some("org.freedesktop.DBus.Properties"),
                    "Get",
                    &(CHOOSER, "version"),
                )
            });
            let _ = tell.send(chooser.is_ok());
        });
    // (a portal that starts slowly is one all the same)
    let portal = asked.is_err() || told.recv_timeout(PORTAL_WAIT).unwrap_or(true);
    portal
        || std::env::var_os("PATH")
            .is_some_and(|p| std::env::split_paths(&p).any(|d| d.join("zenity").is_file()))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A dialog that answers on its second poll, waking its waker on the first.
    struct Later(u8);

    impl Future for Later {
        type Output = &'static str;
        fn poll(mut self: std::pin::Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<&'static str> {
            self.0 += 1;
            if self.0 >= 2 {
                Poll::Ready("picked")
            } else {
                cx.waker().wake_by_ref();
                Poll::Pending
            }
        }
    }

    #[test]
    fn an_answer_arrives_on_a_later_poll_and_wakes_the_window() {
        let dialogs = Shared::default();
        let ctx = egui::Context::default();
        let woken = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let w = Arc::clone(&woken);
        ctx.set_request_repaint_callback(move |_| w.store(true, std::sync::atomic::Ordering::SeqCst));
        poll(&dialogs, &ctx);
        let slot: Slot<String> = Slot::default();
        start(&dialogs, Later(0), slot.clone(), |s: &str| s.to_string());
        assert!(slot.borrow().is_none(), "the dialog has not answered yet");
        assert!(
            woken.load(std::sync::atomic::Ordering::SeqCst),
            "polled at once, the dialog's waker wakes the window"
        );
        poll(&dialogs, &ctx);
        assert_eq!(slot.borrow().as_deref(), Some("picked"));
        assert!(dialogs.borrow().running.is_empty());
    }
}
