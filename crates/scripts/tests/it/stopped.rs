//! A script that is stopped ends with the programs it started, and nobody waits for a program a
//! script left. The interpreter is the tests' own stand-in (`testsupport/script_stand_in.rs`).

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use bicraft_data::connect::{ConnectErrorKind, Connector};
use bicraft_scripts::{Language, ScriptConnector, Settings};

use crate::script_stand_in::{alive, home, starts};
use crate::{caps, tempdir::TempDir};

/// Longer than any of these tests may take: what a script or its program would run by itself.
const LONG: u64 = 30_000;
/// Well past what stopping takes, well before [`LONG`].
const SOON: Duration = Duration::from_secs(8);

fn stand_in(dir: &Path) -> Option<ScriptConnector> {
    Some(ScriptConnector::new(
        Language::Python,
        Settings {
            home: Some(home(dir)?),
            ..Settings::default()
        },
    ))
}

/// At its limit, and when its command is cancelled, a script ends at once with the program it
/// started, which holds its output open; asked again, it is not started again.
#[test]
fn a_stopped_script_ends_with_its_programs() {
    let dir = TempDir::new("scripts-stopped");
    let Some(c) = stand_in(&dir) else { return };
    for cancelled in [false, true] {
        let beat = dir.join(format!("beat-{cancelled}"));
        let log = dir.join(format!("log-{cancelled}"));
        let script = format!(
            "log {}\nleave {LONG} {}\nsleep {LONG}",
            log.display(),
            beat.display()
        );
        let flag = Arc::new(AtomicBool::new(false));
        let _ends = bicraft_env::deadline::stop_with(vec![Arc::clone(&flag)]);
        let raised = {
            let beat = beat.clone();
            std::thread::spawn(move || {
                while cancelled && !beat.exists() {
                    std::thread::sleep(Duration::from_millis(10));
                }
                flag.store(cancelled, Ordering::Relaxed);
            })
        };
        let limit = (!cancelled).then_some(Duration::from_secs(2));
        let start = Instant::now();
        let e = c
            .run_script("Python.Execute", &script, &[], &caps(limit))
            .unwrap_err();
        assert!(start.elapsed() < SOON, "{:?}", start.elapsed());
        assert_eq!(e.kind, ConnectErrorKind::Limit, "{}", e.message);
        raised.join().unwrap();
        assert!(beat.exists(), "the script's program had started");
        assert!(!alive(&beat), "the script's program runs on");
        let again = c
            .run_script("Python.Execute", &script, &[], &caps(limit))
            .unwrap_err();
        assert_eq!((again, starts(&log)), (e, 1));
    }
}

/// A program whose own starter has ended is no longer below the script: it ends with the script all the same.
#[test]
fn a_program_whose_starter_has_ended_is_stopped_too() {
    let dir = TempDir::new("scripts-relay");
    let Some(c) = stand_in(&dir) else { return };
    let beat = dir.join("beat");
    let script = format!("relay {LONG} {}\nsleep {LONG}", beat.display());
    let limit = Some(Duration::from_secs(2));
    let e = c
        .run_script("Python.Execute", &script, &[], &caps(limit))
        .unwrap_err();
    assert_eq!(e.kind, ConnectErrorKind::Limit, "{}", e.message);
    assert!(beat.exists(), "the program had started");
    assert!(!alive(&beat), "the program runs on");
}

/// A script that ends by itself, well or not, is answered at once, whatever a program it left
/// does with its output; that program goes on.
#[test]
fn a_program_a_script_left_is_not_waited_for() {
    let dir = TempDir::new("scripts-left");
    let Some(c) = stand_in(&dir) else { return };
    for (end, fails) in [("frame t|int|7", false), ("fail no such column", true)] {
        let beat = dir.join(format!("beat-{fails}"));
        let script = format!("leave {} {}\n{end}", LONG / 2, beat.display());
        let start = Instant::now();
        let r = c.run_script("Python.Execute", &script, &[], &caps(None));
        assert!(start.elapsed() < SOON, "{:?}", start.elapsed());
        match r {
            Ok(frames) => assert!(!fails && frames.len() == 1, "{frames:?}"),
            Err(e) => assert!(fails && e.message.contains("no such column"), "{}", e.message),
        }
        assert!(
            alive(&beat),
            "a program left by a script that ended is the user's"
        );
    }
}
