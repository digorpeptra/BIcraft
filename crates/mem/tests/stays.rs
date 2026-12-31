//! What an ended question leaves with the allocator, under a limit that follows the machine: a process of its own, for the
//! limit is the process'.
//!
//! Role: check memory

use bicraft_mem::{Class, Watch, global};

/// Where the allocator cannot be asked for what it keeps (Windows, macOS), what is there as a question begins, the window's
/// and its driver's own included, takes no room of it: with little memory left every question was refused.
#[test]
fn what_is_there_as_a_question_begins_refuses_nothing_under_the_machines_limit() {
    const MB: usize = 1 << 20;
    if std::env::var_os("BICRAFT_MEMORY_LIMIT").is_some() {
        println!("skipped: BICRAFT_MEMORY_LIMIT is set");
        return;
    }
    global().set_fallback(Some(200 * MB));
    // (written, or the system gives no page for it)
    let stays = std::hint::black_box(vec![1u8; 300 * MB]);
    let question = Watch::start(Class::Query);
    drop(global().reserve(Class::Query, 64 * MB).expect("what was there"));
    let takes = std::hint::black_box(vec![1u8; 300 * MB]);
    assert!(
        global().reserve(Class::Query, 64 * MB).is_err(),
        "what it takes itself counts"
    );
    drop((question, stays, takes));
}
