//! What is needed at once is made once, whoever leaves, fails or panics meanwhile (`preview_making.rs`).

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Barrier};

use super::{Making, Taken};

type Things = Making<u32, usize, 1>;

/// Where nobody lacks room.
static FREE: bicraft_mem::Pool = bicraft_mem::Pool::new();

/// Waits until somebody waits for `key`.
fn awaited(of: &Things, key: u32) {
    loop {
        let slot = of.slots().get(&key).cloned();
        if slot.is_some_and(|s| s.now().waiting > 0) {
            return;
        }
        std::thread::yield_now();
    }
}

fn mine(of: &Things, key: u32) -> super::Mine<'_, u32, usize, 1> {
    match of.take(&key, &FREE, &|| false) {
        Taken::Mine(m) => m,
        other => panic!("{other:?}"),
    }
}

#[test]
fn those_who_need_it_at_once_are_given_the_one_that_is_made() {
    let (of, makers, together) = (Things::default(), AtomicUsize::new(0), Barrier::new(8));
    let all: Vec<Arc<usize>> = std::thread::scope(|s| {
        let ask = || {
            together.wait();
            match of.take(&1, &FREE, &|| false) {
                Taken::Mine(m) => {
                    makers.fetch_add(1, Ordering::Relaxed);
                    let made = Arc::new(7);
                    m.made(&made);
                    made
                }
                Taken::Made(v) => v,
                other => panic!("{other:?}"),
            }
        };
        let hs: Vec<_> = (0..8).map(|_| s.spawn(ask)).collect();
        hs.into_iter().map(|h| h.join().unwrap()).collect()
    });
    // (one who came once all had let it go would make it again: they hold it until all have it)
    assert_eq!(makers.into_inner(), 1);
    assert!(all.iter().all(|v| Arc::ptr_eq(v, &all[0])));
    drop(all);
    assert!(
        matches!(of.take(&1, &FREE, &|| false), Taken::Mine(_)),
        "nobody holds it"
    );
}

/// The maker lets go of what it made before those who wait have looked: it is held for them.
#[test]
fn what_is_waited_for_is_held_until_it_is_given() {
    let of = Things::default();
    let m = mine(&of, 1);
    std::thread::scope(|s| {
        let waits = s.spawn(|| matches!(of.take(&1, &FREE, &|| false), Taken::Made(v) if *v == 7));
        awaited(&of, 1);
        m.made(&Arc::new(7));
        assert!(waits.join().unwrap());
    });
    assert!(
        of.slots().get(&1).unwrap().now().given.is_none(),
        "held for nobody"
    );
}

#[test]
fn one_of_those_who_wait_makes_what_its_maker_gave_up_or_panicked_on() {
    for panics in [false, true] {
        let (of, held) = (Things::default(), Barrier::new(2));
        std::thread::scope(|s| {
            let (of, held) = (&of, &held);
            let maker = s.spawn(move || {
                let _m = mine(of, 1);
                held.wait();
                awaited(of, 1);
                assert!(!panics, "a test's panic");
            });
            held.wait();
            let waits = s.spawn(move || match of.take(&1, &FREE, &|| false) {
                Taken::Mine(m) => m.made(&Arc::new(9)),
                other => panic!("{other:?}"),
            });
            assert_eq!(maker.join().is_err(), panics);
            waits.join().unwrap();
        });
    }
}

#[test]
fn whoever_leaves_stops_waiting_and_the_others_are_still_given_it() {
    let of = Things::default();
    let m = mine(&of, 1);
    let left = AtomicBool::new(false);
    std::thread::scope(|s| {
        let stays = s.spawn(|| matches!(of.take(&1, &FREE, &|| false), Taken::Made(_)));
        let leaves = s.spawn(|| matches!(of.take(&1, &FREE, &|| left.load(Ordering::Relaxed)), Taken::Left));
        awaited(&of, 1);
        left.store(true, Ordering::Relaxed);
        assert!(leaves.join().unwrap(), "while it is still being made");
        awaited(&of, 1);
        m.made(&Arc::new(7));
        assert!(stays.join().unwrap());
    });
}

/// Two that each make what the other needs next: neither waits, or both would for ever.
#[test]
fn nobody_waits_in_a_ring() {
    let (of, both) = (Things::default(), Barrier::new(2));
    std::thread::scope(|s| {
        let (of, both) = (&of, &both);
        for (own, other) in [(1, 2), (2, 1)] {
            s.spawn(move || {
                let m = mine(of, own);
                both.wait();
                assert!(matches!(of.take(&other, &FREE, &|| false), Taken::Alone));
                both.wait();
                m.made(&Arc::new(0));
            });
        }
    });
}
