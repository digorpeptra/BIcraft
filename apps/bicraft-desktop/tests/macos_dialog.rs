//! Public issue #29 on a Mac: the desktop app must stay up while a native file dialog is shown
//! and the main run loop runs for a moment inside it, as AppKit runs it for a trackpad gesture.
//! winit holds back the events that come while its handler is busy and delivers them when the main
//! run loop next runs in its default mode. A dialog that blocks inside the handler (0.8.0) then
//! gets them inside that handler: "tried to handle event while another event is currently being
//! handled", and the process aborts. Wake-ups, clicks and drags alone do not reach it.
//!
//! A `harness = false` test, since eframe needs the main thread. It runs only on macOS with
//! `BICRAFT_MACOS_GUI_TEST=1` (a session that can show a window: CI's macOS test job,
//! docs/dev/checks.md "The desktop app in a real window"); anywhere else it prints a note and exits 0.
//!
//! The nested run needs AppKit calls that Rust reaches only through `unsafe`, which the workspace
//! forbids. So the test writes a small Objective-C library ([`NESTED`]), builds it with `clang`
//! and loads it with `DYLD_INSERT_LIBRARIES` into copies of itself, one for each of [`CASES`]
//! ([`CASE_VAR`]): Open, Save As and New project's folder, each as the app shows it
//! (`bicraft_desktop::dialogs`, a sheet on the window) and as 0.8.0 did (a blocking
//! `rfd::FileDialog` called from the frame). Every 100 ms while a panel is up, the library runs
//! the main run loop for 20 ms; after [`TIMES`] such runs it ends the process with [`SURVIVED`].
//! The app's dialogs must get there, and the blocking ones must abort: a blocking dialog that
//! lives means that the test no longer sees the issue, and fails it too.
//!
//! Each copy is the real app in a real window, in the desktop's own shell
//! (`bicraft_desktop::shell_with`, no settings file, no recovery journal) with the Retail
//! template open. Open is asked by Cmd+O, an egui key event through eframe's `raw_input_hook`
//! (in-process input, no OS-level input); the two others by the app's own functions, called in
//! the frame as its buttons do. A second thread asks for a repaint every few milliseconds.

use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, ExitStatus};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use bicraft_ui::source::Origin;

#[path = "../../../testsupport/tempdir.rs"]
mod tempdir;

/// The variable that turns the test on (macOS only).
const VAR: &str = "BICRAFT_MACOS_GUI_TEST";
/// The case a copy of the test runs ([`Case::name`]); unset in the test itself.
const CASE_VAR: &str = "BICRAFT_MACOS_DIALOG_CASE";
/// The runs of the main run loop inside a dialog.
const TIMES: u32 = 100;
/// The exit code of a copy that lived through [`TIMES`] runs.
const SURVIVED: i32 = 77;
/// The pause between two wake-ups.
const EVERY: Duration = Duration::from_millis(5);
/// How long the dialog may take to come up.
const OPENING: Duration = Duration::from_secs(60);
/// How long the runs may take once the dialog is up.
const RUNNING: Duration = Duration::from_secs(60);
/// How long a copy may take in all, its start included.
const WHOLE: Duration = Duration::from_secs(180);
/// The pause between two asks until the dialog is up.
const PRESS_EVERY: Duration = Duration::from_secs(1);
/// What winit says when an event is delivered inside its handler.
const NESTED_EVENT: &str = "tried to handle event while another event is currently being handled";

/// The library: a timer of the main run loop, also in the mode of a modal panel. While a file
/// panel is up it runs the loop in its default mode, as AppKit does for a gesture.
const NESTED: &str = r#"
#import <AppKit/AppKit.h>
#include <stdio.h>
#include <unistd.h>

static int runs = 0;

__attribute__((constructor)) static void start(void) {
    NSTimer *t = [NSTimer timerWithTimeInterval:0.1 repeats:YES block:^(NSTimer *timer) {
        BOOL up = NO;
        for (NSWindow *w in [NSApp windows])
            up |= [w isKindOfClass:[NSSavePanel class]] && [w isVisible];
        if (!up) return;
        if (runs == 0) {
            printf("macos_dialog: the panel is up, the run loop runs inside it\n");
            fflush(stdout);
        }
        [[NSRunLoop currentRunLoop] runUntilDate:[NSDate dateWithTimeIntervalSinceNow:0.02]];
        runs += 1;
        if (runs == TIMES) {
            printf("macos_dialog: alive after %d runs of the loop\n", runs);
            fflush(stdout);
            _exit(SURVIVED);
        }
    }];
    [[NSRunLoop mainRunLoop] addTimer:t forMode:NSRunLoopCommonModes];
    [[NSRunLoop mainRunLoop] addTimer:t forMode:NSModalPanelRunLoopMode];
}
"#;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Dialog {
    Open,
    SaveAs,
    Folder,
}

/// A dialog, and whether it blocks inside the frame as 0.8.0's did.
#[derive(Clone, Copy)]
struct Case {
    name: &'static str,
    dialog: Dialog,
    blocking: bool,
}

const fn case(name: &'static str, dialog: Dialog, blocking: bool) -> Case {
    Case {
        name,
        dialog,
        blocking,
    }
}

/// The app's own dialogs first: a copy that aborted may leave the system's crash report behind.
const CASES: [Case; 6] = [
    case("open", Dialog::Open, false),
    case("save-as", Dialog::SaveAs, false),
    case("folder", Dialog::Folder, false),
    case("open-blocking", Dialog::Open, true),
    case("save-as-blocking", Dialog::SaveAs, true),
    case("folder-blocking", Dialog::Folder, true),
];

fn main() -> ExitCode {
    // cargo-nextest (the gate) first lists the tests as libtest does: one test, not ignored
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|a| a == "--list") {
        if !args.iter().any(|a| a == "--ignored") {
            println!("macos_dialog: test");
        }
        return ExitCode::SUCCESS;
    }
    if !cfg!(target_os = "macos") || std::env::var_os(VAR).is_none_or(|v| v != "1") {
        println!(
            "macos_dialog: skipped (it runs on macOS with {VAR}=1, in a session that can show a window)"
        );
        return ExitCode::SUCCESS;
    }
    if let Ok(name) = std::env::var(CASE_VAR) {
        let Some(case) = CASES.iter().find(|c| c.name == name) else {
            println!("macos_dialog: FAILED: no case {name}");
            return ExitCode::FAILURE;
        };
        return window(*case);
    }
    match every_case() {
        Ok(()) => {
            println!("macos_dialog: ok: the app's dialogs live, the blocking ones abort");
            ExitCode::SUCCESS
        }
        Err(e) => {
            println!("macos_dialog: FAILED: {e}");
            ExitCode::FAILURE
        }
    }
}

/// Runs a copy of the test for each case, all of them even when one fails, so the log shows both ways.
fn every_case() -> Result<(), String> {
    let dir = tempdir::TempDir::new("macos-dialog");
    let library = build(dir.path())?;
    let mut failed = Vec::new();
    for case in &CASES {
        println!("macos_dialog: {}: starting", case.name);
        let verdict = run(case, &library, dir.path()).and_then(|(end, said)| judge(case, end, &said));
        match verdict {
            Ok(why) => println!("macos_dialog: {}: ok: {why}", case.name),
            Err(why) => {
                println!("macos_dialog: {}: FAILED: {why}", case.name);
                failed.push(case.name);
            }
        }
    }
    if failed.is_empty() {
        Ok(())
    } else {
        Err(failed.join(", "))
    }
}

/// Builds [`NESTED`] in `dir`, for the processor this test was built for.
fn build(dir: &Path) -> Result<PathBuf, String> {
    let source = dir.join("nested.m");
    let library = dir.join("libnested.dylib");
    std::fs::write(&source, NESTED).map_err(|e| format!("the library's source: {e}"))?;
    let arch = match std::env::consts::ARCH {
        "aarch64" => "arm64",
        other => other,
    };
    let built = Command::new("clang")
        .args(["-dynamiclib", "-fobjc-arc", "-framework", "AppKit", "-arch", arch])
        .arg(format!("-DTIMES={TIMES}"))
        .arg(format!("-DSURVIVED={SURVIVED}"))
        .arg("-o")
        .arg(&library)
        .arg(&source)
        .status()
        .map_err(|e| format!("clang does not start: {e}"))?;
    if built.success() {
        Ok(library)
    } else {
        Err(format!("clang cannot build the library: {built}"))
    }
}

/// Runs a copy of the test for `case` with `library` in it: how it ended and its standard error.
fn run(case: &Case, library: &Path, dir: &Path) -> Result<(ExitStatus, String), String> {
    let errors = dir.join(format!("{}.txt", case.name));
    let file = std::fs::File::create(&errors).map_err(|e| format!("{}: {e}", errors.display()))?;
    let me = std::env::current_exe().map_err(|e| format!("the test's own path: {e}"))?;
    let mut copy = Command::new(me)
        .env(CASE_VAR, case.name)
        .env("DYLD_INSERT_LIBRARIES", library)
        .stderr(file)
        .spawn()
        .map_err(|e| format!("the copy does not start: {e}"))?;
    let start = Instant::now();
    let end = loop {
        match copy.try_wait() {
            Ok(Some(end)) => break Ok(end),
            Ok(None) if start.elapsed() < WHOLE => std::thread::sleep(Duration::from_millis(50)),
            Ok(None) => break Err(format!("still running after {} s", WHOLE.as_secs())),
            Err(e) => break Err(format!("the copy cannot be waited for: {e}")),
        }
    };
    if end.is_err() {
        let _ = copy.kill();
        let _ = copy.wait();
    }
    let said = std::fs::read(&errors).map_err(|e| format!("{}: {e}", errors.display()))?;
    let said = String::from_utf8_lossy(&said).into_owned();
    // the CI log shows what winit said
    eprint!("{said}");
    Ok((end?, said))
}

/// Whether a copy of `case` ended as it must, and in what words.
fn judge(case: &Case, end: ExitStatus, said: &str) -> Result<String, String> {
    let survived = end.code() == Some(SURVIVED);
    match (case.blocking, survived) {
        (false, true) => Ok(format!("the app lived through {TIMES} runs of the loop")),
        (false, false) => Err(format!("the app did not live through them: {end}")),
        (true, true) => Err("a blocking dialog lived: this test does not see issue #29".into()),
        (true, false) if aborted(end) && said.contains(NESTED_EVENT) => {
            Ok(format!("a blocking dialog aborts, as 0.8.0 did: {end}"))
        }
        (true, false) => Err(format!("a blocking dialog ended, but not from issue #29: {end}")),
    }
}

/// Whether the process ended with SIGABRT.
#[cfg(unix)]
fn aborted(end: ExitStatus) -> bool {
    std::os::unix::process::ExitStatusExt::signal(&end) == Some(6)
}

#[cfg(not(unix))]
fn aborted(_: ExitStatus) -> bool {
    false
}

/// The app in its window with the dialog of `case`; the library ends the process.
fn window(case: Case) -> ExitCode {
    // the dialog is up once the shell's own is called
    let opened = Arc::new(AtomicBool::new(false));
    let shell = shell(case, &opened);
    let mut app = bicraft_desktop::App::new("en-US", shell);
    // a document, so Cmd+O reaches the Open dialog (the start screen takes the keys)
    app.open_origin(Origin::Template {
        id: "retail".into(),
        name: "Retail".into(),
        lang: "en-US".into(),
    });
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("BIcraft (issue #29 test)")
            .with_inner_size([1024.0, 700.0]),
        ..Default::default()
    };
    let r = eframe::run_native(
        "BIcraft",
        options,
        Box::new(move |cc| {
            waker(cc.egui_ctx.clone(), Arc::clone(&opened));
            Ok(Box::new(Window {
                app,
                dialog: case.dialog,
                opened,
                next_press: Instant::now() + PRESS_EVERY,
                held: false,
            }))
        }),
    );
    match r {
        Ok(()) => println!("macos_dialog: FAILED: the window closed before the test ended"),
        Err(e) if e.to_string().contains("WGPU error") => {
            println!("macos_dialog: FAILED: no GPU surface on this runner ({e}), not a BIcraft bug");
        }
        Err(e) => println!("macos_dialog: FAILED: the window did not run: {e}"),
    }
    ExitCode::FAILURE
}

/// The desktop's shell, whose dialogs say that they are called; `case.blocking` puts 0.8.0's in
/// their place.
fn shell(case: Case, opened: &Arc<AtomicBool>) -> bicraft_ui::shell::Shell {
    let mut shell = bicraft_desktop::shell_with(None, None);
    let blocking = case.blocking;
    let (native, flag) = (shell.pick_file.take(), Arc::clone(opened));
    shell.pick_file = Some(Box::new(move |lang, slot| {
        up(&flag);
        if blocking {
            *slot.borrow_mut() = Some(rfd::FileDialog::new().pick_file());
        } else if let Some(pick) = native.as_ref() {
            pick(lang, slot);
        }
    }));
    let (native, flag) = (shell.pick_save.take(), Arc::clone(opened));
    shell.pick_save = Some(Box::new(move |lang, title, name, folder, exts, slot| {
        up(&flag);
        if blocking {
            *slot.borrow_mut() = Some(rfd::FileDialog::new().save_file());
        } else if let Some(pick) = native.as_ref() {
            pick(lang, title, name, folder, exts, slot);
        }
    }));
    let (native, flag) = (shell.pick_folder.take(), Arc::clone(opened));
    shell.pick_folder = Some(Box::new(move |lang, slot| {
        up(&flag);
        if blocking {
            *slot.borrow_mut() = Some(rfd::FileDialog::new().pick_folder());
        } else if let Some(pick) = native.as_ref() {
            pick(lang, slot);
        }
    }));
    shell
}

fn up(opened: &AtomicBool) {
    opened.store(true, Ordering::SeqCst);
    println!("macos_dialog: the dialog is called");
}

/// The second thread: waits for the dialog, then wakes the event loop every [`EVERY`]. It ends the
/// process with exit 1 when the dialog never came up or the library did not end it in time.
fn waker(ctx: egui::Context, opened: Arc<AtomicBool>) {
    std::thread::spawn(move || {
        let start = Instant::now();
        while !opened.load(Ordering::SeqCst) {
            if start.elapsed() > OPENING {
                println!(
                    "macos_dialog: FAILED: the dialog did not come up within {} s",
                    OPENING.as_secs()
                );
                std::process::exit(1);
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        let start = Instant::now();
        while start.elapsed() < RUNNING {
            ctx.request_repaint();
            std::thread::sleep(EVERY);
        }
        println!(
            "macos_dialog: FAILED: {TIMES} runs of the loop did not end within {} s",
            RUNNING.as_secs()
        );
        std::process::exit(1);
    });
}

/// The app's window, with the dialog asked for again until it is up.
struct Window {
    app: bicraft_desktop::App,
    dialog: Dialog,
    opened: Arc<AtomicBool>,
    next_press: Instant,
    /// Cmd is down (pressed in the last pass).
    held: bool,
}

impl Window {
    /// Whether to ask for the dialog now.
    fn due(&mut self) -> bool {
        let now = Instant::now();
        if self.opened.load(Ordering::SeqCst) || now < self.next_press {
            return false;
        }
        self.next_press = now + PRESS_EVERY;
        true
    }
}

impl eframe::App for Window {
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.app.logic(ctx);
        if !self.opened.load(Ordering::SeqCst) {
            ctx.request_repaint_after(PRESS_EVERY);
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.app.ui(ui);
        match self.dialog {
            Dialog::Open => {}
            Dialog::SaveAs => {
                if self.due() {
                    let key = egui::Id::unique("macos_dialog.save_as");
                    self.app
                        .pick_save_at(key, true, "Save as", "Retail.pbix", &["pbix"]);
                }
            }
            Dialog::Folder => {
                if self.due() {
                    self.app.new_project("Retail", None);
                }
            }
        }
    }

    fn raw_input_hook(&mut self, _ctx: &egui::Context, raw: &mut egui::RawInput) {
        // Cmd is let go the pass after the press (egui keeps the last modifiers of a pass)
        if self.held {
            raw.events
                .push(egui::Event::ModifiersChanged(egui::Modifiers::NONE));
            self.held = false;
        }
        if self.dialog != Dialog::Open || !self.due() {
            return;
        }
        let command = egui::Modifiers::COMMAND;
        raw.events.push(egui::Event::ModifiersChanged(command));
        self.held = true;
        for pressed in [true, false] {
            raw.events.push(egui::Event::Key {
                key: egui::Key::O,
                physical_key: Some(egui::Key::O),
                pressed,
                repeat: false,
                modifiers: command,
            });
        }
    }
}
