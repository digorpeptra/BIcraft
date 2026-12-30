//! The limit of a process whose evaluations are watched: in a process of its own, for the limit is the process'.
//!
//! Role: check memory (server)

use bicraft_mem::{Class, Watch, set_limit, watch_evaluations};

/// Memory that nothing reserves, as an allocator keeps it, over what is let pass beside a small limit.
fn unreserved() -> Vec<u8> {
    std::hint::black_box(vec![1u8; 400 << 20])
}

/// What stays with the allocator once a question ended takes no room of the next one, where it cannot be asked for: on a Mac
/// every question after a large one was refused, twelve bytes over a limit of 512 MB of which nothing was reserved.
#[test]
fn what_an_ended_question_leaves_with_the_allocator_refuses_nobody() {
    watch_evaluations();
    set_limit(Some(16 << 20));
    let mut first = Watch::start(Class::Query);
    let stays = unreserved();
    assert!(first.room(1).is_err(), "what a question takes counts");
    drop(first);
    let mut next = Watch::start(Class::Query);
    assert!(next.room(1 << 20).is_ok(), "what is there as it begins does not");
    let more = unreserved();
    assert!(next.room(1).is_err(), "what it takes itself does");
    drop((stays, more));
}
