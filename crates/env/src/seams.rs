//! The sizes that cut a loop into tasks, blocks and parts, and those that choose a way: numbers of the
//! program, which tests alone may draw at random (`docs/dev/storage-engine.md`, "The cuts drawn at random").
//!
//! A [`Seam`] is its number and nothing else in every program: [`Seam::get`] is then a constant. With the
//! feature `drawn-seams`, which only the tests of the crates above turn on, a thread inside [`with`] reads
//! another number, made of a seed and the cut's name: always the same within one draw, whoever asks, so that a
//! loop and its tasks agree. Outside, the real one.
//!
//! Role: cap function (test)

/// A size that decides where a loop is cut or which way is taken.
#[derive(Debug, Clone, Copy)]
pub struct Seam {
    size: usize,
    #[cfg(feature = "drawn-seams")]
    name: &'static str,
    /// What is drawn is a multiple of it.
    #[cfg(feature = "drawn-seams")]
    step: usize,
    /// What is drawn, where not any small size will do.
    #[cfg(feature = "drawn-seams")]
    among: &'static [usize],
    /// The size in every program, drawn too: `size` may be one that the tests of a crate lower.
    #[cfg(feature = "drawn-seams")]
    real: usize,
}

impl Seam {
    /// The cut `name` (`crate::file::NAME`), of `size` in every program.
    #[cfg_attr(not(feature = "drawn-seams"), allow(unused_variables))]
    pub const fn new(name: &'static str, size: usize) -> Seam {
        Seam {
            size,
            #[cfg(feature = "drawn-seams")]
            name,
            #[cfg(feature = "drawn-seams")]
            step: 1,
            #[cfg(feature = "drawn-seams")]
            among: &[],
            #[cfg(feature = "drawn-seams")]
            real: size,
        }
    }

    /// Drawn as `real` too, the size of every program where `size` is one that the tests of a crate lower.
    #[cfg_attr(not(feature = "drawn-seams"), allow(unused_variables, unused_mut))]
    #[must_use]
    pub const fn or(mut self, real: usize) -> Seam {
        #[cfg(feature = "drawn-seams")]
        {
            self.real = real;
        }
        self
    }

    /// Drawn as a multiple of `step`, which the code around it needs.
    #[cfg_attr(not(feature = "drawn-seams"), allow(unused_variables, unused_mut))]
    #[must_use]
    pub const fn of(mut self, step: usize) -> Seam {
        #[cfg(feature = "drawn-seams")]
        {
            self.step = step;
        }
        self
    }

    /// Drawn among `sizes` alone.
    #[cfg_attr(not(feature = "drawn-seams"), allow(unused_variables, unused_mut))]
    #[must_use]
    pub const fn among(mut self, sizes: &'static [usize]) -> Seam {
        #[cfg(feature = "drawn-seams")]
        {
            self.among = sizes;
        }
        self
    }

    /// The size.
    #[cfg(not(feature = "drawn-seams"))]
    #[inline(always)]
    pub const fn get(self) -> usize {
        self.size
    }

    /// The size, or the one this thread's draw gives it.
    #[cfg(feature = "drawn-seams")]
    pub fn get(self) -> usize {
        drawn::size(self)
    }
}

#[cfg(feature = "drawn-seams")]
pub use drawn::{Draw, current, is_drawn, known, met, sizes, with};

/// Whether this thread's cuts are drawn: never in a program.
#[cfg(not(feature = "drawn-seams"))]
#[inline(always)]
pub const fn is_drawn() -> bool {
    false
}

/// The draw a loop starts under, for its tasks: nothing in a program.
#[derive(Debug, Clone, Default)]
pub struct Around(#[cfg(feature = "drawn-seams")] Option<std::sync::Arc<Draw>>);

impl Around {
    /// This thread's.
    #[inline(always)]
    pub fn here() -> Around {
        Around(
            #[cfg(feature = "drawn-seams")]
            current(),
        )
    }

    /// `f`, on whatever thread, under it.
    #[inline(always)]
    pub fn run<R>(&self, f: impl FnOnce() -> R) -> R {
        #[cfg(feature = "drawn-seams")]
        if !drawn::is_here(self.0.as_ref()) {
            return with(self.0.clone(), f);
        }
        f()
    }
}

#[cfg(feature = "drawn-seams")]
mod drawn {
    use std::cell::RefCell;
    use std::collections::{BTreeMap, BTreeSet, HashMap};
    use std::sync::{Arc, Mutex, OnceLock, PoisonError};

    use super::Seam;

    /// What a cut is drawn among, times its step: one, neighbours of powers of two, and a few others.
    const SIZES: &[usize] = &[
        1, 2, 3, 4, 5, 7, 8, 9, 13, 16, 17, 31, 32, 33, 50, 64, 65, 100, 129,
    ];

    /// A draw of every cut.
    #[derive(Debug, Clone, Default)]
    pub struct Draw {
        /// What the sizes are made of; `None`: they are the real ones, but for those of `fixed`.
        pub seed: Option<u64>,
        /// Those not of `fixed` have the program's own size.
        pub all_real: bool,
        /// The sizes given to some cuts by name.
        pub fixed: BTreeMap<String, usize>,
        /// The cuts of the program's own size.
        pub real: BTreeSet<String>,
    }

    impl Draw {
        /// Every cut drawn from `seed`.
        pub fn of(seed: u64) -> Draw {
            Draw {
                seed: Some(seed),
                ..Draw::default()
            }
        }

        /// The cut `name` of `size`, the others real.
        pub fn one(name: &str, size: usize) -> Draw {
            Draw {
                fixed: BTreeMap::from([(name.to_string(), size)]),
                ..Draw::default()
            }
        }

        /// Every cut of the program's own size, those that the tests of a crate lower too.
        pub fn whole() -> Draw {
            Draw {
                all_real: true,
                ..Draw::default()
            }
        }

        fn size(&self, seam: Seam) -> usize {
            // (the first told: `fixed` may have it too)
            if self.real.contains(seam.name) {
                return seam.real;
            }
            if let Some(n) = self.fixed.get(seam.name) {
                return *n;
            }
            if self.all_real {
                return seam.real;
            }
            let Some(seed) = self.seed else {
                return seam.size;
            };
            // (FNV-1a of the name, then the finalizer of splitmix64)
            let mut x = seam.name.bytes().fold(seed ^ 0xCBF2_9CE4_8422_2325, |h, b| {
                (h ^ u64::from(b)).wrapping_mul(0x0000_0100_0000_01B3)
            });
            x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
            x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
            x ^= x >> 31;
            // one time of four the real one, so that a small cut is met beside others that are not
            if x.is_multiple_of(4) {
                return seam.size;
            }
            let x = (x >> 8) as usize;
            let pick = |of: &[usize]| of.get(x % of.len().max(1)).copied();
            match seam.among {
                [] => pick(SIZES).map_or(seam.size, |n| n.saturating_mul(seam.step)),
                among => pick(among).unwrap_or(seam.size),
            }
        }
    }

    /// What tells a cut from another: its name, and its sizes and step, for two may have one name.
    type Cut = (&'static str, [usize; 3]);
    type Given = (Arc<Draw>, HashMap<Cut, usize>);
    type Sizes = RefCell<Option<Given>>;

    thread_local! {
        /// The draw of this thread, and the sizes it gave so far.
        static NOW: Sizes = RefCell::new(everywhere().map(|d| (d, HashMap::new())));
    }

    /// The draw of the threads that were given none: that of the seed `BICRAFT_DRAWN_SEAMS`, for a whole run of the tests of
    /// a crate (a test of which way is taken then fails, not one of what is answered).
    fn everywhere() -> Option<Arc<Draw>> {
        static ALL: OnceLock<Option<Arc<Draw>>> = OnceLock::new();
        ALL.get_or_init(|| {
            let seed = crate::var("BICRAFT_DRAWN_SEAMS").ok()?;
            Some(Arc::new(Draw::of(seed.trim().parse().ok()?)))
        })
        .clone()
    }

    /// Whether `draw` is this thread's.
    pub(super) fn is_here(draw: Option<&Arc<Draw>>) -> bool {
        NOW.with(|now| match (now.try_borrow().as_deref(), draw) {
            (Ok(Some((here, _))), Some(draw)) => Arc::ptr_eq(here, draw),
            (Ok(None), None) => true,
            _ => false,
        })
    }

    /// The cuts read inside a draw since the program started: how many threads read each, and how many of them
    /// another size than the real one.
    static MET: Mutex<BTreeMap<&'static str, (u64, u64)>> = Mutex::new(BTreeMap::new());

    /// The same cuts, by name.
    static KNOWN: Mutex<BTreeMap<&'static str, Seam>> = Mutex::new(BTreeMap::new());

    pub(super) fn size(seam: Seam) -> usize {
        NOW.with(|now| {
            let Ok(mut now) = now.try_borrow_mut() else {
                return seam.size;
            };
            let Some((draw, sizes)) = now.as_mut() else {
                return seam.size;
            };
            let cut = (seam.name, [seam.size, seam.real, seam.step]);
            *sizes.entry(cut).or_insert_with(|| {
                let n = draw.size(seam);
                let mut known = KNOWN.lock().unwrap_or_else(PoisonError::into_inner);
                known.entry(seam.name).or_insert(seam);
                drop(known);
                let mut met = MET.lock().unwrap_or_else(PoisonError::into_inner);
                let (all, other) = met.entry(seam.name).or_default();
                *all = all.saturating_add(1);
                *other = other.saturating_add(u64::from(n != seam.size));
                n
            })
        })
    }

    /// The draw of this thread, for a thread that works for it ([`with`]).
    pub fn current() -> Option<Arc<Draw>> {
        NOW.with(|now| now.try_borrow().ok()?.as_ref().map(|(d, _)| Arc::clone(d)))
    }

    /// Whether this thread's cuts are drawn.
    pub fn is_drawn() -> bool {
        NOW.with(|now| now.try_borrow().is_ok_and(|n| n.is_some()))
    }

    /// `f`, the cuts read on this thread being those of `draw`; the real ones for `None`.
    pub fn with<R>(draw: Option<Arc<Draw>>, f: impl FnOnce() -> R) -> R {
        struct Before(Option<Given>);
        impl Drop for Before {
            fn drop(&mut self) {
                NOW.with(|now| *now.borrow_mut() = self.0.take());
            }
        }
        let _before = Before(NOW.with(|now| now.replace(draw.map(|d| (d, HashMap::new())))));
        f()
    }

    /// The cuts read inside a draw so far: the name of each, its size in every program, and the one that the tests of a crate
    /// give it outside a draw.
    pub fn known() -> Vec<(&'static str, usize, usize)> {
        let known = KNOWN.lock().unwrap_or_else(PoisonError::into_inner);
        known.values().map(|s| (s.name, s.real, s.size)).collect()
    }

    /// The cuts read so far in the program, with what this thread's draw gives each.
    pub fn sizes() -> Vec<(String, usize)> {
        let known = KNOWN.lock().unwrap_or_else(PoisonError::into_inner).clone();
        known
            .into_values()
            .map(|s| (s.name.to_string(), size(s)))
            .collect()
    }

    /// The cuts read inside a draw so far, with how many threads read each and how many of them another size than
    /// the real one.
    pub fn met() -> BTreeMap<&'static str, (u64, u64)> {
        MET.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }
}

#[cfg(all(test, feature = "drawn-seams"))]
mod tests {
    use std::sync::Arc;

    use super::{Draw, Seam, current, is_drawn, with};

    const ONE: Seam = Seam::new("env::ONE", 1 << 20);
    const BY_SEVEN: Seam = Seam::new("env::BY_SEVEN", 700).of(7);

    #[test]
    fn a_draw_holds_for_the_threads_that_are_given_it_and_ends_with_them() {
        let sizes: Vec<usize> = (0..64)
            .map(|seed| {
                with(Some(Arc::new(Draw::of(seed))), || {
                    let (here, given) = (ONE.get(), current());
                    let there = std::thread::scope(|s| {
                        s.spawn(|| {
                            assert!(!is_drawn());
                            with(given, || ONE.get())
                        })
                        .join()
                        .unwrap()
                    });
                    assert_eq!(here, there);
                    assert!(BY_SEVEN.get().is_multiple_of(7));
                    here
                })
            })
            .collect();
        assert_eq!(ONE.get(), 1 << 20);
        assert!(sizes.contains(&(1 << 20)) && sizes.iter().any(|n| *n < 10));
        // by name, and left real by name
        let mut named = Draw::one("env::ONE", 11);
        assert_eq!(with(Some(Arc::new(named.clone())), || ONE.get()), 11);
        named = Draw::of(0);
        named.real.insert("env::ONE".into());
        assert_eq!(with(Some(Arc::new(named)), || ONE.get()), 1 << 20);
    }

    /// Two cuts that share a name have each its own size, whichever a thread asks first: a loop cut by one of them, whose tasks
    /// ran on threads that had asked the other, took rows twice and left others out.
    #[test]
    fn two_cuts_of_one_name_keep_their_own_sizes() {
        const SHORT: Seam = Seam::new("env::SHARED", 1 << 14);
        const LONG: Seam = Seam::new("env::SHARED", 1 << 16);
        let whole = Some(Arc::new(Draw::whole()));
        let first = with(whole.clone(), || (SHORT.get(), LONG.get()));
        let (long, short) = with(whole, || (LONG.get(), SHORT.get()));
        assert_eq!(first, (short, long));
        assert!(short < long);
    }
}
