//! What a program of one user holds without having reserved it, under a limit they chose: a process of its own, for the limit is
//! the process'.
//!
//! Role: check memory (watch)

use bicraft_mem::{Class, Watch, follow_system, served_limit, set_limit};

/// Memory that nothing reserves, as an allocator keeps it, over what is let pass beside a small limit.
fn unreserved() -> Vec<u8> {
    std::hint::black_box(vec![1u8; 200 << 20])
}

/// A question that takes what it did not say is refused under a limit someone chose, as on a server (G1089: 869 MB held under
/// 478, 266 of them said); what the program held before its first question, its window and its fonts, takes no room of it.
#[test]
fn a_limit_someone_chose_is_that_of_what_the_questions_hold() {
    follow_system();
    set_limit(Some(16 << 20));
    let window = unreserved();
    let mut question = Watch::start(Class::Query);
    assert!(
        question.room(1 << 20).is_ok(),
        "the program itself does not count"
    );
    let taken = unreserved();
    assert!(question.room(1).is_err(), "what a question takes counts");
    assert_eq!(
        served_limit(),
        None,
        "the files of one's own are not held to a server's sizes"
    );
    drop((window, taken));
}
