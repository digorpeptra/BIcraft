//! Test-only stand-in for the Python interpreter of `Python.Execute`, so that the tests on how a
//! script is started and stopped run on every machine, with or without Python.
//!
//! Included with a `#[path]` attribute beside `tempdir.rs`, as that file says. [`home`] compiles
//! [`PROGRAM`] with the `rustc` that builds the tests into a folder an interpreter's home
//! directory may be; `None`, with a note, where there is no compiler. The stand-in is started as
//! Python is, on BIcraft's wrapper and the run's folder, and does what each line of `script.py`
//! says:
//!
//! - `log FILE`: adds a line to FILE (how many times the script was started);
//! - `leave MILLISECONDS FILE`: starts a program that holds the script's output open, adds a byte
//!   to FILE every 20 ms and ends after that long, and waits for its first byte;
//! - `relay MILLISECONDS FILE`: the same program, started by another that has ended since;
//! - `sleep MILLISECONDS`;
//! - `fail TEXT`: writes TEXT to the error output and fails;
//! - `frame NAME|KINDS|VALUES`: leaves a data frame of one row, its columns named by their kinds.
#![allow(dead_code)]

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

const PROGRAM: &str = r##"
use std::io::Write;
use std::time::{Duration, Instant};
fn add(file: &str, text: &str) {
    let f = std::fs::OpenOptions::new().create(true).append(true).open(file);
    f.unwrap().write_all(text.as_bytes()).unwrap();
}
fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args[0] == "hold" {
        let begun = Instant::now();
        let long = Duration::from_millis(args[1].parse().unwrap());
        while begun.elapsed() < long {
            add(&args[2], ".");
            std::thread::sleep(Duration::from_millis(20));
        }
        return;
    }
    if args[0] == "relay" {
        std::process::Command::new(std::env::current_exe().unwrap())
            .args(["hold", &args[1], &args[2]]).spawn().unwrap();
        return;
    }
    let dir = std::path::PathBuf::from(&args[2]);
    let mut frames = String::new();
    for line in std::fs::read_to_string(dir.join("script.py")).unwrap().lines() {
        let (what, with) = line.split_once(' ').unwrap();
        match what {
            "log" => add(with, "started\n"),
            "leave" | "relay" => {
                let (long, file) = with.split_once(' ').unwrap();
                let role = if what == "leave" { "hold" } else { "relay" };
                let mut started = std::process::Command::new(std::env::current_exe().unwrap())
                    .args([role, long, file]).spawn().unwrap();
                if what == "relay" {
                    started.wait().unwrap();
                }
                while !std::path::Path::new(file).exists() {
                    std::thread::sleep(Duration::from_millis(5));
                }
            }
            "sleep" => std::thread::sleep(Duration::from_millis(with.parse().unwrap())),
            "fail" => {
                eprintln!("{with}");
                std::process::exit(1);
            }
            "frame" => {
                let parts: Vec<&str> = with.split('|').collect();
                let row = |t: &str| {
                    let cells: Vec<String> = t.split(',').map(|c| format!("\"{c}\"")).collect();
                    cells.join(",") + "\n"
                };
                let n = frames.lines().count();
                let text = row(parts[1]) + &row(parts[1]) + &row(parts[2]);
                std::fs::write(dir.join("out").join(format!("{n}.csv")), text).unwrap();
                frames += &row(&format!("{},{n}.csv", parts[0]));
            }
            _ => panic!("{line}"),
        }
    }
    std::fs::write(dir.join("out").join("frames.csv"), frames).unwrap();
}
"##;

/// Makes `dir` the home directory of the stand-in; `None`, with a note, without a compiler.
pub fn home(dir: &Path) -> Option<PathBuf> {
    let source = dir.join("stand_in.rs");
    std::fs::write(&source, PROGRAM).unwrap();
    std::fs::create_dir_all(dir.join("bin")).unwrap();
    let exe = dir
        .join("bin")
        .join(format!("python3{}", std::env::consts::EXE_SUFFIX));
    let rustc = std::env::var_os("RUSTC").unwrap_or_else(|| "rustc".into());
    let made = Command::new(rustc)
        .args(["--edition", "2021", "-o"])
        .arg(&exe)
        .arg(&source)
        .output();
    match made {
        Ok(o) => {
            assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
            Some(dir.to_path_buf())
        }
        Err(e) => {
            eprintln!("note: no rustc here ({e}); the stand-in script test is skipped");
            None
        }
    }
}

/// How many times the script that logs to `file` was started.
pub fn starts(file: &Path) -> usize {
    std::fs::read_to_string(file).map_or(0, |t| t.lines().count())
}

/// Whether the program that writes to `file` runs on.
pub fn alive(file: &Path) -> bool {
    let size = || std::fs::metadata(file).map_or(0, |m| m.len());
    let begun = Instant::now();
    let before = size();
    while begun.elapsed() < Duration::from_millis(700) {
        std::thread::sleep(Duration::from_millis(20));
        if size() != before {
            return true;
        }
    }
    false
}
