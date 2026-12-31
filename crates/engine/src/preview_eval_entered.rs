//! Who still enters the old evaluator from the product's code where questions are evaluated by blocks
//! (`docs/dev/engine.md`, "The older evaluator"): counted by the place in the source that does, in builds with debug
//! assertions, which every test has. What the evaluator asks of itself is not counted.
//!
//! `BICRAFT_OLD_CALLERS=FILE` adds a line to `FILE` for each such place that an evaluation met, with how many times and
//! why the plan had left the question; `BICRAFT_OLD_CALLERS=-` writes how it got there instead.
//!
//! Role: count dax-expression query

use super::Engine;

/// The evaluator entered, until it is left.
#[must_use]
pub(super) struct Door(#[cfg(debug_assertions)] bool);

/// Where, and why the plan had left the question, when it had been asked.
#[cfg(any(debug_assertions, test))]
type Place = (&'static str, u32, Option<Box<str>>);

/// The places an evaluation entered the evaluator from.
#[derive(Default)]
pub(super) struct Entered {
    #[cfg(debug_assertions)]
    inside: bool,
    #[cfg(debug_assertions)]
    by: std::collections::BTreeMap<Place, u64>,
    #[cfg(debug_assertions)]
    left: Option<Box<str>>,
}

impl Entered {
    /// Notes why the plan left the question it was asked last (`None`: it did not).
    pub(super) fn left(&mut self, _why: Option<&str>) {
        #[cfg(debug_assertions)]
        {
            self.left = _why.map(Box::from);
        }
    }
}

#[cfg(test)]
thread_local! {
    static MET: std::cell::RefCell<std::collections::BTreeMap<Place, u64>> = const { std::cell::RefCell::new(std::collections::BTreeMap::new()) };
}

/// The places this thread entered the evaluator from since the last time it was asked.
#[cfg(test)]
pub(in crate::preview) fn met() -> Vec<String> {
    let met = MET.with(|m| std::mem::take(&mut *m.borrow_mut()));
    met.into_iter()
        .map(|((file, line, why), n)| format!("{file}:{line} ({n}) {}", why.unwrap_or_default()))
        .collect()
}

/// Notes the caller of the evaluator of a visual's rows one after the other (`preview.rs`), an older one yet.
#[track_caller]
pub(in crate::preview) fn beside() {
    #[cfg(debug_assertions)]
    if super::batch::on() {
        let at = std::panic::Location::caller();
        let mut one = Entered::default();
        one.by.insert((at.file(), at.line(), None), 1);
    }
}

impl Engine<'_, '_> {
    /// Notes the caller, when it is not the evaluator itself.
    #[track_caller]
    #[inline(always)]
    pub(super) fn enter(&mut self) -> Door {
        #[cfg(debug_assertions)]
        {
            let was = std::mem::replace(&mut self.entered.inside, true);
            if !was && self.store.is_some() && super::batch::on() {
                let at = std::panic::Location::caller();
                if bicraft_env::var("BICRAFT_OLD_CALLERS").is_ok_and(|v| v == "-") {
                    eprintln!(
                        "entered from {at}:\n{}",
                        std::backtrace::Backtrace::force_capture()
                    );
                }
                let at = (at.file(), at.line(), self.entered.left.clone());
                let n = self.entered.by.entry(at).or_default();
                *n = n.saturating_add(1);
            }
            Door(was)
        }
        #[cfg(not(debug_assertions))]
        Door()
    }

    #[inline(always)]
    pub(super) fn leave(&mut self, _door: Door) {
        #[cfg(debug_assertions)]
        {
            self.entered.inside = _door.0;
        }
    }
}

#[cfg(debug_assertions)]
impl Drop for Entered {
    fn drop(&mut self) {
        use std::io::Write;
        if self.by.is_empty() {
            return;
        }
        #[cfg(test)]
        MET.with(|m| {
            for (at, n) in &self.by {
                let all = &mut *m.borrow_mut();
                let of = all.entry(at.clone()).or_default();
                *of = of.saturating_add(*n);
            }
        });
        let Some(path) = bicraft_env::var_os("BICRAFT_OLD_CALLERS").filter(|p| p != "-") else {
            return;
        };
        let lines: String = (self.by.iter())
            .map(|((file, line, why), n)| {
                format!(
                    "{file}:{line}\t{n}\t{}\n",
                    why.as_deref().unwrap_or_default().replace('\n', " ")
                )
            })
            .collect();
        // (one write a time: several tests add to the file)
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
            let _ = f.write_all(lines.as_bytes());
        }
    }
}
