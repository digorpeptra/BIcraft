//! Says the numbers BIcraft reads of this machine's memory and the limit it takes from them, before, while and after it
//! holds some: `cargo run -p bicraft-mem --example memory_seen -- 1G` (512M when nothing is said).
//!
//! Role: print memory

fn main() {
    let asked = std::env::args().nth(1).unwrap_or_else(|| "512M".into());
    let bytes = match bicraft_mem::parse_bytes(&asked) {
        Ok(b) => usize::try_from(b.unwrap_or(0)).unwrap_or(0),
        Err(e) => {
            eprintln!("{e}");
            return;
        }
    };
    bicraft_mem::follow_system();
    println!("{} {}", std::env::consts::OS, std::env::consts::ARCH);
    say("at first");
    // (written, or the system gives no page for it)
    let held = std::hint::black_box(vec![1u8; bytes]);
    say(&format!("holding {} more", bicraft_mem::size_text(held.len())));
    drop(held);
    say("once let go of");
}

fn say(when: &str) {
    // (the limit is looked at again ten times a second)
    std::thread::sleep(std::time::Duration::from_millis(150));
    drop(bicraft_mem::global().reserve(bicraft_mem::Class::Io, 1));
    println!("\n{when}");
    let text = |b: Option<u64>| {
        b.map_or("not said".into(), |b| {
            bicraft_mem::size_text(usize::try_from(b).unwrap_or(usize::MAX))
        })
    };
    for (name, bytes) in bicraft_mem::numbers_seen() {
        println!("  {name:<50} {:>14}", text(bytes));
    }
    println!(
        "  {:<50} {:>14}",
        "BIcraft's limit",
        text(bicraft_mem::limit().map(|b| b as u64))
    );
}
