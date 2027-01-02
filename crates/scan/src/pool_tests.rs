//! The worker pool: results in order, panics caught, the background pool kept apart, and the
//! micro-benches behind its design (`docs/dev/column-store.md`, "The worker pool"):
//! `cargo test --release -p bicraft-scan pool_ -- --ignored --nocapture`.

#![allow(clippy::unwrap_used, clippy::panic, clippy::indexing_slicing)]
use std::collections::HashSet;
use std::time::{Duration, Instant};

use super::*;
use crate::*;

fn thread_name() -> String {
    std::thread::current().name().unwrap_or("").to_string()
}

#[test]
fn pool_maps_in_order_on_any_number_of_tasks() {
    for n in [0usize, 1, 2, 3, 7, 64, 300] {
        let got = map(n, |i| i * 3).unwrap();
        assert_eq!(got, (0..n).map(|i| i * 3).collect::<Vec<_>>());
    }
    let mut items: Vec<u64> = vec![0; 1000];
    assert!(each(items.chunks_mut(37).collect(), |i, c: &mut [u64]| c
        .fill(i as u64)));
    for (r, v) in items.iter().enumerate() {
        assert_eq!(*v, (r / 37) as u64);
    }
}

#[test]
fn pool_task_panic_is_a_failure_not_a_crash() {
    for n in [1usize, 2, 9] {
        assert!(!run(n, |i| {
            if i == n - 1 {
                panic!("task {i} fails on purpose");
            }
        }));
        assert!(
            map(n, |i| if i == 0 {
                panic!("first task fails on purpose")
            } else {
                i
            })
            .is_none()
        );
    }
    // the pool's workers survive: the next loops run in full
    for _ in 0..3 {
        assert_eq!(map(16, |i| i).unwrap(), (0..16).collect::<Vec<_>>());
    }
}

#[test]
fn pool_nested_loops_complete() {
    let got = map(6, |i| map(5, |j| i * 10 + j).unwrap().iter().sum::<usize>()).unwrap();
    let want: Vec<usize> = (0..6).map(|i| (0..5).map(|j| i * 10 + j).sum()).collect();
    assert_eq!(got, want);
}

#[test]
fn pool_background_loops_stay_off_the_foreground_workers() {
    let names = std::thread::spawn(|| {
        set_background(Some(3));
        assert!(is_background());
        // nested loops of a background task stay in the background pool too
        let names = map(12, |_| {
            let mut n = map(4, |_| thread_name()).unwrap();
            n.push(thread_name());
            std::thread::sleep(Duration::from_millis(2));
            n
        })
        .unwrap();
        set_background(None);
        names.concat()
    })
    .join()
    .unwrap();
    assert!(names.iter().any(|n| n.starts_with("bicraft-bg-")), "{names:?}");
    assert!(!names.iter().any(|n| n.starts_with("bicraft-scan-")), "{names:?}");
    let fg = std::thread::spawn(|| {
        map(12, |_| {
            std::thread::sleep(Duration::from_millis(2));
            thread_name()
        })
        .unwrap()
    })
    .join()
    .unwrap();
    assert!(!fg.iter().any(|n| n.starts_with("bicraft-bg-")), "{fg:?}");
}

/// The loops of a short query end while those of a long one hold their workers.
#[test]
fn pool_a_short_loop_does_not_wait_for_a_long_one() {
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    let (ended, late, started) = (
        AtomicBool::new(false),
        AtomicBool::new(false),
        AtomicUsize::new(0),
    );
    let threads = configured_threads();
    std::thread::scope(|sc| {
        sc.spawn(|| {
            // every worker of the loop is held until the other loops have ended
            run(threads, |_| {
                started.fetch_add(1, Ordering::SeqCst);
                let from = Instant::now();
                while !ended.load(Ordering::SeqCst) {
                    if from.elapsed() > Duration::from_secs(20) {
                        late.store(true, Ordering::SeqCst);
                        return;
                    }
                    std::thread::yield_now();
                }
            });
        });
        // (fewer than all when another test has a loop)
        let from = Instant::now();
        while started.load(Ordering::SeqCst) < threads && from.elapsed() < Duration::from_millis(300) {
            std::thread::yield_now();
        }
        for _ in 0..3 {
            assert_eq!(map(8, |i| i).unwrap(), (0..8).collect::<Vec<_>>());
        }
        ended.store(true, Ordering::SeqCst);
    });
    assert!(!late.load(Ordering::SeqCst), "it waited for the long loop");
}

#[test]
fn pool_loops_at_once_share_the_workers() {
    for threads in 1..40 {
        assert_eq!(helpers(threads, 1), threads - 1);
        let mut before = usize::MAX;
        for loops in 1..=threads + 1 {
            let n = helpers(threads, loops);
            assert!(n <= before, "{threads} threads, {loops} loops");
            before = n;
        }
        assert_eq!(before, 0);
    }
}

/// The sample sort is the sort: few values and many, in order, backwards, all the same.
#[test]
fn pool_sort_is_the_sort() {
    let mut r = 7u64;
    let mut next = |n: u64| {
        r = r
            .wrapping_mul(0x5851_F42D_4C95_7F2D)
            .wrapping_add(0x1405_7B7E_F767_814F);
        (r >> 33) % n
    };
    for n in [
        0usize,
        1,
        2 * SORTED.get() - 1,
        2 * SORTED.get(),
        100_003,
        300_000,
    ] {
        for values in [1u64, 3, 1000, u64::from(u32::MAX)] {
            let mut v: Vec<(u32, u32)> = (0..n).map(|i| (next(values) as u32, i as u32)).collect();
            for order in 0..3 {
                let mut want = v.clone();
                want.sort_unstable();
                let mut got = v.clone();
                sort(&mut got);
                assert!(got == want, "{n} of {values}, {order}");
                v = want;
                if order == 1 {
                    v.reverse();
                }
            }
        }
    }
}

#[test]
fn pool_concat_joins_parts_of_any_size() {
    for sizes in [
        vec![],
        vec![0, 3, 0],
        vec![40_000, 0, 1, 1_100_001, 16_384],
        vec![9; 9_000],
    ] {
        let mut n = 0u32;
        let mut part = |len: usize| -> Vec<u32> {
            n += len as u32;
            (n - len as u32..n).collect()
        };
        let parts: Vec<Vec<u32>> = sizes.iter().map(|s| part(*s)).collect();
        assert_eq!(concat(&parts), parts.concat());
    }
}

#[test]
fn pool_fill_rows_gives_each_row_its_place() {
    for (width, n) in [(3usize, 5usize), (3, 400_000), (1, 20_000), (0, 4)] {
        let mut out = vec![0usize; width * n];
        fill_rows(&mut out, width, |i, row| {
            row.iter_mut().zip(0..).for_each(|(o, k)| *o = i * 10 + k)
        });
        assert!((0..width * n).all(|at| out[at] == at / width * 10 + at % width));
    }
}

/// Waking the pool against starting scoped threads, per loop of `n` empty tasks.
#[test]
#[ignore]
fn pool_start_cost() {
    let reps = 200;
    for n in [1usize, 2, 4, 10, 20] {
        let t = Instant::now();
        for _ in 0..reps {
            std::thread::scope(|sc| {
                for _ in 0..n {
                    sc.spawn(|| std::hint::black_box(0));
                }
            });
        }
        let scoped = t.elapsed().as_secs_f64() / reps as f64;
        run(n, |i| {
            std::hint::black_box(i);
        });
        let t = Instant::now();
        for _ in 0..reps {
            run(n, |i| {
                std::hint::black_box(i);
            });
        }
        let pooled = t.elapsed().as_secs_f64() / reps as f64;
        println!(
            "tasks {n:>2}  scoped threads {:>8.1} µs  pool {:>6.1} µs",
            scoped * 1e6,
            pooled * 1e6
        );
    }
}

/// A foreground scan's latency alone, while a background loop of scans runs on the background
/// pool (the aggregation build's arrangement), and while the same loop shares the foreground
/// pool (what a single pool would do).
#[test]
#[ignore]
fn pool_foreground_latency_under_background_load() {
    let n = 32_000_000usize;
    let codes: Vec<u32> = (0..n as u32)
        .map(|i| i.wrapping_mul(2_654_435_761) % 1000)
        .collect();
    let lut: Vec<u32> = (0..1000u32).map(|c| c % 10).collect();
    let per_code: Vec<Option<i64>> = (0..1000).map(Some).collect();
    let sum = |codes: &[u32]| {
        let all = Selection::all(codes.len());
        let key = Key::new(vec![KeyPart {
            codes: Col::Plain(codes),
            lut: Some(&lut),
            card: 10,
        }])
        .unwrap();
        scan(
            &all,
            &key,
            Some(Col::Plain(codes)),
            threads_for(codes.len(), 240),
            || IntSums::new(10, &per_code),
        )
        .unwrap()
    };
    let fg: &[u32] = &codes[..1_000_000];
    let measure = |label: &str| {
        let mut t: Vec<f64> = (0..60)
            .map(|_| {
                let s = Instant::now();
                std::hint::black_box(sum(fg));
                std::thread::sleep(Duration::from_millis(3));
                s.elapsed().as_secs_f64() - 0.003
            })
            .collect();
        t.sort_by(f64::total_cmp);
        println!(
            "{label:<44} median {:>6.2} ms  p90 {:>6.2} ms",
            t[t.len() / 2] * 1e3,
            t[t.len() * 9 / 10] * 1e3
        );
    };
    sum(fg);
    measure("foreground alone");
    for background in [true, false] {
        let stop = std::sync::atomic::AtomicBool::new(false);
        std::thread::scope(|sc| {
            sc.spawn(|| {
                let quarter = (configured_threads() / 4).max(1);
                set_threads(Some(quarter));
                if background {
                    set_background(Some(quarter));
                }
                while !stop.load(std::sync::atomic::Ordering::Relaxed) {
                    std::hint::black_box(sum(&codes));
                }
            });
            std::thread::sleep(Duration::from_millis(50));
            measure(if background {
                "with a build on the background pool"
            } else {
                "with a build sharing the foreground pool"
            });
            stop.store(true, std::sync::atomic::Ordering::Relaxed);
        });
    }
}

/// The room asked for after the rows is there: one more row does not double millions of them.
#[test]
fn rows_and_the_blank_one_after_them_take_no_more_than_that() {
    let codes: Vec<u32> = (0..300_000).map(|i| i % 700).collect();
    let packed = kernel_tests::pack_rle(&codes, 5_000);
    for column in [Col::Plain(&codes), Col::Packed(&packed)] {
        let mut rows = mapped_and(column, 1, |c| c + 1);
        assert!(rows.iter().zip(&codes).all(|(a, b)| *a == b + 1) && rows.len() == codes.len());
        rows.push(1);
        assert!(rows.capacity() < codes.len() + codes.len() / 2);
    }
}

#[test]
fn pool_rows_per_thread_follow_the_wake_cost() {
    let r = crate::rows_per_thread();
    if bicraft_env::var("BICRAFT_SCAN_ROWS_PER_THREAD").is_err() {
        assert!(r.is_power_of_two() && ((1 << 16)..=(1 << 19)).contains(&r), "{r}");
    }
    println!("wake round trip {} ns, {r} rows per worker", wake_round_trip_ns());
}

/// The first loop of a process that asks how many rows are worth a worker may be one that a task of another loop
/// starts, on every worker at once: none of them waits for the others.
#[test]
fn pool_rows_per_thread_asked_first_inside_a_loop_do_not_wait() {
    let (done, ended) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        for _ in 0..20 {
            let fresh = std::sync::OnceLock::new();
            let inside = map(8, |_| {
                std::thread::sleep(Duration::from_millis(1));
                crate::rows_measured(&fresh)
            });
            assert!(inside.is_some_and(|all| all.iter().all(|r| *r >= 1 << 16)));
            assert!(fresh.get().is_none() && crate::rows_measured(&fresh) >= 1 << 16);
            assert!(fresh.get().is_some());
        }
        let _ = done.send(());
    });
    assert!(
        ended.recv_timeout(Duration::from_secs(60)).is_ok(),
        "the loops wait for one another"
    );
}

/// `f`, stopped when it does not end: a loop that waits for itself would hold the tests up for ever.
fn ends(f: impl FnOnce() + Send + 'static) {
    let (done, ended) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        f();
        let _ = done.send(());
    });
    let ended = ended.recv_timeout(Duration::from_secs(60));
    assert!(ended.is_ok(), "the loops wait for one another, or a task failed");
}

/// G863: a value whose making is a loop, first asked for by every task of another loop at once, is made, once.
#[test]
fn pool_a_value_made_by_a_loop_is_made_inside_another() {
    ends(|| {
        for _ in 0..50 {
            let (cell, made) = (OnceLock::new(), AtomicUsize::new(0));
            let make = || {
                made.fetch_add(1, Ordering::Relaxed);
                map(64, |i| {
                    std::thread::sleep(Duration::from_micros(20));
                    i
                })
            };
            let read = map(16, |_| cell.once(make).as_ref().map(Vec::len));
            assert!(read.is_some_and(|all| all.iter().all(|n| *n == Some(64))));
            assert_eq!(made.load(Ordering::Relaxed), 1);
        }
    });
}

/// The loops of [`alone`] stay on the thread that starts them, and those after it do not.
#[test]
fn pool_alone_keeps_the_loops_on_their_thread() {
    let here = std::thread::current().id();
    let ids = || {
        map(32, |_| {
            std::thread::sleep(Duration::from_millis(1));
            std::thread::current().id()
        })
    };
    assert!(alone(ids).unwrap().iter().all(|id| *id == here));
    assert!(catch_unwind(|| alone(|| panic!("on purpose"))).is_err());
    assert!(!is_alone());
    if process_threads() > 1 {
        assert!(ids().unwrap().iter().any(|id| *id != here));
    }
}

/// Under a [`Stop`] a loop ends early and gives nothing: neither its caller nor a value made once gets a part of it, also
/// when a task of another loop starts it.
#[test]
fn pool_loops_told_to_stop_give_nothing_of_what_they_made() {
    ends(|| {
        for nested in [false, true] {
            let (done, cell) = (Arc::new(AtomicUsize::new(0)), OnceLock::new());
            let seen = Arc::clone(&done);
            let stop = Stop::when(move || seen.load(Ordering::Relaxed) >= 40);
            let make = || {
                table(2_000 * TABLE_PART.get(), |i| {
                    if i % TABLE_PART.get() == 0 {
                        done.fetch_add(1, Ordering::Relaxed);
                    }
                    1u8
                })
            };
            let r = stoppable(stop, || match nested {
                true => map(3, |_| cell.once(make).len()).map_or(0, |v| v.len()),
                false => cell.once(make).len(),
            });
            assert_eq!(r, Err(Stopped));
            assert!(done.load(Ordering::Relaxed) < 1_000, "it ran to its end");
            assert!(cell.get().is_none(), "a part was kept");
            // (nobody stops the next one, and the teams are free)
            assert!(cell.once(make).iter().all(|v| *v == 1));
        }
    });
}

/// What is to be whole ends whatever the stop says, and what looks by itself does not wait for a loop; another panic is no
/// stop.
#[test]
fn pool_a_stop_reaches_what_looks_for_it_alone() {
    let told = || Stop::when(|| true);
    let whole = |n: usize| map(n, |i| i).map(|v| v.len());
    assert_eq!(stoppable(told(), || unstopped(|| whole(64))), Ok(Some(64)));
    assert_eq!(
        stoppable(told(), || [1, 2].iter().for_each(|_| look())),
        Err(Stopped)
    );
    assert_eq!(stoppable(Stop::when(|| false), || whole(64)), Ok(Some(64)));
    look();
    let other = catch_unwind(|| stoppable(told(), || resume_unwind(Box::new("another"))));
    assert!(other.is_err_and(|why| why.is::<&str>()));
}

/// A loop started by what is dropped while the stack unwinds runs whole: a second panic there would end the process.
#[test]
fn pool_what_is_dropped_by_a_stop_may_run_loops() {
    struct Loops<'a>(&'a AtomicUsize);
    impl Drop for Loops<'_> {
        fn drop(&mut self) {
            self.0
                .store(map(64, |i| i).map_or(0, |v| v.len()), Ordering::Relaxed);
        }
    }
    let ran = AtomicUsize::new(0);
    let r = stoppable(Stop::when(|| true), || {
        let _loops = Loops(&ran);
        look();
    });
    assert_eq!((r, ran.load(Ordering::Relaxed)), (Err(Stopped), 64));
}

/// Each worker is asked for what it keeps, parked or at work: one asked inside of a loop does it after it (G961).
#[test]
fn pool_every_worker_gives_back_what_it_keeps() {
    static ASKED: Mutex<Vec<std::thread::ThreadId>> = Mutex::new(Vec::new());
    bicraft_mem::set_give_back(|| {
        if let Ok(mut asked) = ASKED.lock() {
            asked.push(std::thread::current().id());
        }
    });
    let ends = |ids: &HashSet<std::thread::ThreadId>| {
        let until = Instant::now() + Duration::from_secs(20);
        loop {
            let asked = ASKED.lock().unwrap().clone();
            if ids.iter().all(|id| asked.contains(id)) {
                return;
            }
            assert!(Instant::now() < until, "a worker kept what it had");
            std::thread::sleep(Duration::from_millis(1));
        }
    };
    let workers = || -> HashSet<std::thread::ThreadId> {
        let slow = |_| {
            std::thread::sleep(Duration::from_millis(2));
            std::thread::current().id()
        };
        map(32, slow).unwrap().into_iter().collect()
    };
    let parked = workers();
    ASKED.lock().unwrap().clear();
    bicraft_mem::give_back_everywhere();
    ends(&parked);
    let met = Mutex::new(HashSet::new());
    run(32, |i| {
        std::thread::sleep(Duration::from_millis(2));
        met.lock().unwrap().insert(std::thread::current().id());
        if i == 0 {
            ASKED.lock().unwrap().clear();
            bicraft_mem::give_back_everywhere();
        }
    });
    ends(&met.into_inner().unwrap());
}

/// A value that nobody ends making holds whoever waits for it no longer than their caller or their time (G879), on one thread or in
/// a loop; when its maker fails, one of those who wait makes it.
#[test]
fn who_waits_for_a_value_leaves_when_told_to_stop() {
    let release = AtomicBool::new(false);
    let cell: OnceLock<u32> = OnceLock::new();
    let making = AtomicBool::new(false);
    std::thread::scope(|sc| {
        let maker = sc.spawn(|| {
            *cell.once(|| {
                making.store(true, Ordering::SeqCst);
                while !release.load(Ordering::SeqCst) {
                    std::thread::sleep(Duration::from_millis(1));
                }
                7
            })
        });
        while !making.load(Ordering::SeqCst) {
            std::thread::yield_now();
        }
        for in_a_loop in [false, true] {
            let since = Instant::now();
            let stop = Stop::when(move || since.elapsed() > Duration::from_millis(100));
            let waited = stoppable(stop, || match in_a_loop {
                true => map(4, |_| *cell.once(|| 8)).map_or(0, |v| v.iter().sum()),
                false => *cell.once(|| 8),
            });
            assert_eq!(waited, Err(Stopped), "in a loop: {in_a_loop}");
        }
        release.store(true, Ordering::SeqCst);
        assert_eq!(maker.join().unwrap(), 7);
    });
    assert_eq!(*cell.once(|| 8), 7);

    let cell: OnceLock<u32> = OnceLock::new();
    let making = AtomicBool::new(false);
    std::thread::scope(|sc| {
        let fails = sc.spawn(|| {
            catch_unwind(AssertUnwindSafe(|| {
                *cell.once(|| {
                    making.store(true, Ordering::SeqCst);
                    std::thread::sleep(Duration::from_millis(50));
                    resume_unwind(Box::new("no value"));
                })
            }))
            .is_err()
        });
        while !making.load(Ordering::SeqCst) {
            std::thread::yield_now();
        }
        assert_eq!(*cell.once(|| 9), 9);
        assert!(fails.join().unwrap());
    });
}

/// A long question that others come beside leaves them one processor, for a while; alone, or short, it has all it would have. (Of one
/// thread's own questions: the switch and the counts are the process's.)
#[test]
fn a_long_question_leaves_a_processor_to_those_that_come_beside_it() {
    share();
    let release = AtomicBool::new(false);
    std::thread::scope(|sc| {
        // (another question runs all along)
        sc.spawn(|| {
            question(|| {
                while !release.load(Ordering::SeqCst) {
                    std::thread::sleep(Duration::from_millis(1));
                }
            })
        });
        while ASKING.load(Ordering::SeqCst) == 0 {
            std::thread::yield_now();
        }
        question(|| {
            assert_eq!(left_to_others(3), 3, "short");
            std::thread::sleep(LONG);
            assert_eq!(left_to_others(3), 2);
            assert_eq!(left_to_others(1), 1, "never the last");
            question(|| assert_eq!(left_to_others(3), 2, "a part of the same"));
            std::thread::sleep(Duration::from_millis(LEAVES_FOR + 50));
            // (the pool's other tests ask no question)
            assert_eq!(left_to_others(3), 3, "nobody came since");
        });
        release.store(true, Ordering::SeqCst);
    });
    assert_eq!(left_to_others(3), 3, "outside a question");
}
