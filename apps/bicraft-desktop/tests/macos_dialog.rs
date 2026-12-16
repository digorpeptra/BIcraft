//! Public issue #29 on a Mac: the desktop app must stay up while its native Open dialog is
//! shown and the event loop is woken again and again (0.8.0 aborted there, from winit's
//! "tried to handle event while another event is currently being handled"). Wake-ups alone
//! do not reach that abort: the 0.8.0 code passed this test on GitHub's `macos-15-intel` runner
//! (docs/ci.md), so it guards that the dialog comes up and the app keeps running, not the abort.
//!
//! A `harness = false` test, since eframe needs the main thread. It runs only on macOS with
//! `BICRAFT_MACOS_GUI_TEST=1` (a session that can show a window: CI's macOS test job,
//! docs/ci.md "macOS"); anywhere else it prints a note and exits 0.
//!
//! The real app in a real window, in the desktop's own shell (`bicraft_desktop::shell_with`, no
//! settings file, no recovery journal) with the Retail template open. Cmd+O goes in as an egui
//! key event through eframe's `raw_input_hook` (in-process input, no OS-level input) and takes
//! the app's own path to the shell's `pick_file`, the native Open dialog (a sheet on the window
//! since the fix, `bicraft_desktop::dialogs`). While the dialog is up, a second thread asks for a repaint every few milliseconds for 10 s, then ends the
//! process with exit 0 and says how many wake-ups it sent. An abort before then fails the test.

use std::process::ExitCode;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use bicraft_ui::source::Origin;

/// The variable that turns the test on (macOS only).
const VAR: &str = "BICRAFT_MACOS_GUI_TEST";
/// How long the event loop is woken while the dialog is up.
const WAKING: Duration = Duration::from_secs(10);
/// The pause between two wake-ups.
const EVERY: Duration = Duration::from_millis(5);
/// How long the dialog may take to come up.
const OPENING: Duration = Duration::from_secs(60);
/// The pause between two Cmd+O presses until the dialog is up.
const PRESS_EVERY: Duration = Duration::from_secs(1);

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
    // the dialog is up once the app's own Open dialog is called
    let opened = Arc::new(AtomicBool::new(false));
    let mut shell = bicraft_desktop::shell_with(None, None);
    let native = shell.pick_file.take();
    let flag = Arc::clone(&opened);
    shell.pick_file = Some(Box::new(move |lang, slot| {
        flag.store(true, Ordering::SeqCst);
        println!("macos_dialog: the Open dialog is up");
        if let Some(pick) = native.as_ref() {
            pick(lang, slot);
        }
    }));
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
    let flag = Arc::clone(&opened);
    let r = eframe::run_native(
        "BIcraft",
        options,
        Box::new(move |cc| {
            waker(cc.egui_ctx.clone(), Arc::clone(&flag));
            Ok(Box::new(Window {
                app,
                opened: flag,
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

/// The second thread: waits for the dialog, then wakes the event loop every [`EVERY`] for
/// [`WAKING`] and ends the process with exit 0 (or 1 when the dialog never came up).
fn waker(ctx: egui::Context, opened: Arc<AtomicBool>) {
    std::thread::spawn(move || {
        let start = Instant::now();
        while !opened.load(Ordering::SeqCst) {
            if start.elapsed() > OPENING {
                println!(
                    "macos_dialog: FAILED: the Open dialog did not come up within {} s",
                    OPENING.as_secs()
                );
                std::process::exit(1);
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        let start = Instant::now();
        let mut sent = 0u64;
        while start.elapsed() < WAKING {
            ctx.request_repaint();
            sent = sent.saturating_add(1);
            std::thread::sleep(EVERY);
        }
        println!(
            "macos_dialog: ok: the app stayed up for {} s with the Open dialog shown, {sent} wake-ups",
            WAKING.as_secs()
        );
        std::process::exit(0);
    });
}

/// The app's window, with Cmd+O pressed through egui's input until the dialog is up.
struct Window {
    app: bicraft_desktop::App,
    opened: Arc<AtomicBool>,
    next_press: Instant,
    /// Cmd is down (pressed in the last pass).
    held: bool,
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
    }

    fn raw_input_hook(&mut self, _ctx: &egui::Context, raw: &mut egui::RawInput) {
        // Cmd is let go the pass after the press (egui keeps the last modifiers of a pass)
        if self.held {
            raw.events
                .push(egui::Event::ModifiersChanged(egui::Modifiers::NONE));
            self.held = false;
        }
        let now = Instant::now();
        if self.opened.load(Ordering::SeqCst) || now < self.next_press {
            return;
        }
        self.next_press = now + PRESS_EVERY;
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
