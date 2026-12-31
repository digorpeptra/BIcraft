//! Big values the window is done with (a snapshot, a page's picture, a visual's rows) are freed on
//! a thread of their own. The source's and the render thread made them; freed on the window's
//! thread they take the lock of the memory they came from, which on Linux those threads can hold
//! for tens of milliseconds, and a snapshot is a tree of many small pieces (docs/dev/checks.md,
//! "Where the time of a frame goes"). The C library also gives the window the small pieces it freed for
//! its next values, which then grow under that same lock: so the window works on copies of the
//! answers it takes apart ([`own`]) and frees none of the originals. Whichever pane lets go of such a value last, [`Kept`] holds it
//! still, and hands it to that thread at the end of the frame. In the browser, which has one
//! thread, it is freed there and then.
//! Role: remove memory (ui)

use std::any::Any;
use std::sync::Arc;

/// A value shared by the window's panes and its threads.
type Shared = Arc<dyn Any + Send + Sync>;

/// The big values in use.
#[derive(Default)]
pub struct Kept(Vec<Shared>);

impl Kept {
    /// Holds `v` until nothing else does.
    pub fn keep<T: Any + Send + Sync>(&mut self, v: &Arc<T>) {
        let v: Shared = Arc::<T>::clone(v);
        self.0.push(v);
    }

    /// Hands over what only this still holds (nobody else can take it up again).
    pub fn sweep(&mut self) {
        if self.0.iter().any(|v| Arc::strong_count(v) == 1) {
            let (done, used) = std::mem::take(&mut self.0)
                .into_iter()
                .partition(|v| Arc::strong_count(v) == 1);
            self.0 = used;
            later::<Vec<Shared>>(done);
        }
    }

    /// How many are held (tests).
    #[cfg(test)]
    pub(crate) fn len(&self) -> usize {
        self.0.len()
    }
}

/// The window's own copy of `v`, which another thread made; `v` itself is freed off the window's
/// thread. For answers read and dropped at once: what is kept or large goes in an `Arc` instead.
#[cfg(not(target_arch = "wasm32"))]
pub fn own<T: Any + Send + Clone>(v: T) -> T {
    let mine = v.clone();
    later(v);
    mine
}

/// One thread: `v` is the window's already.
#[cfg(target_arch = "wasm32")]
pub fn own<T>(v: T) -> T {
    v
}

/// Frees `v` on the discarding thread, or here when it cannot start.
#[cfg(not(target_arch = "wasm32"))]
pub fn later<T: Any + Send>(v: T) {
    use std::sync::OnceLock;
    use std::sync::mpsc::{Sender, channel};

    static BIN: OnceLock<Option<Sender<Box<dyn Any + Send>>>> = OnceLock::new();
    let bin = BIN.get_or_init(|| {
        let (tx, rx) = channel::<Box<dyn Any + Send>>();
        std::thread::Builder::new()
            .name("bicraft-discard".into())
            .spawn(move || rx.into_iter().for_each(drop))
            .ok()
            .map(|_| tx)
    });
    if let Some(tx) = bin {
        let _ = tx.send(Box::new(v));
    }
}

#[cfg(target_arch = "wasm32")]
pub fn later<T>(v: T) {
    drop(v);
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc::{Sender, channel};
    use std::thread::ThreadId;
    use std::time::Duration;

    /// Says on which thread it is freed.
    struct Told(Sender<ThreadId>);

    impl Drop for Told {
        fn drop(&mut self) {
            let _ = self.0.send(std::thread::current().id());
        }
    }

    #[test]
    fn a_value_is_freed_once_unused_and_on_another_thread() {
        let (tx, freed) = channel();
        let v = Arc::new(Told(tx));
        let mut kept = Kept::default();
        kept.keep(&v);
        kept.sweep();
        assert_eq!(kept.len(), 1, "still used");
        drop(v);
        assert!(freed.try_recv().is_err(), "freed by its last user");
        kept.sweep();
        assert_eq!(kept.len(), 0);
        let on = freed.recv_timeout(Duration::from_secs(60)).unwrap();
        assert_ne!(on, std::thread::current().id());
    }

    /// Names itself where it is freed; a copy says it is one.
    struct Answer {
        copy: bool,
        freed: Sender<(bool, ThreadId)>,
    }

    impl Clone for Answer {
        fn clone(&self) -> Answer {
            Answer {
                copy: true,
                freed: self.freed.clone(),
            }
        }
    }

    impl Drop for Answer {
        fn drop(&mut self) {
            let _ = self.freed.send((self.copy, std::thread::current().id()));
        }
    }

    #[test]
    fn the_window_works_on_its_copy_of_an_answer() {
        let (freed, seen) = channel();
        let mine = own(Answer { copy: false, freed });
        assert!(mine.copy);
        let (copy, on) = seen.recv_timeout(Duration::from_secs(60)).unwrap();
        assert!(!copy && on != std::thread::current().id());
    }
}
