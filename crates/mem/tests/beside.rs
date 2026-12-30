//! What a process holds without having reserved it, under a limit that follows the machine: a process of its own, for the
//! tests of the library share theirs.
#![cfg(target_os = "linux")]

use bicraft_mem::{Class, global};

/// Memory that nobody reserved takes room, so that what is asked for beside it is refused before the system ends the
/// process (G1068); once it is freed there is room again.
#[test]
fn memory_that_was_not_reserved_takes_room_of_the_machines_limit() {
    const MB: usize = 1 << 20;
    if std::env::var_os("BICRAFT_MEMORY_LIMIT").is_some() {
        println!("skipped: BICRAFT_MEMORY_LIMIT is set");
        return;
    }
    global().set_fallback(Some(200 * MB));
    drop(global().reserve(Class::Query, 64 * MB).unwrap());
    // (written, or the system gives no page for it)
    let unknown = std::hint::black_box(vec![1u8; 300 * MB]);
    let refused = global().reserve(Class::Query, 64 * MB).unwrap_err();
    assert!(refused.fallback, "{refused}");
    drop(unknown);
    drop(global().reserve(Class::Query, 64 * MB).unwrap());
}
