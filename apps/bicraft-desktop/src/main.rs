//! `bicraft`: the BIcraft desktop app (docs/dev/interface.md).
//!
//! ```text
//! bicraft [FILE] [--lang TAG]                               a .pbix, .pbit, .pbip (or project folder), .bim
//! bicraft --server URL --workspace ID [--lang TAG]          a BIcraft server (token: BICRAFT_SERVER_TOKEN)
//! bicraft --register | --unregister                         Windows: per-user Start menu entry and Open with
//! bicraft [FILE] --control PORT [--control-file F]          the UI control channel (docs/dev/interface.md)
//! bicraft [FILE] --renderer wgpu|gl                         the window's renderer (default wgpu)
//! bicraft [FILE] --play 20s                                 full screen, the pages one after the other in a loop
//! bicraft [FILE] --render OUT.png [--size WxH] [--scale N] [--set JSON]
//!                                                           the window drawn with no window
//! bicraft --help | --version
//! ```
//!
//! A Windows GUI program (no console window): `--register`, `--help` and `--version` print to
//! standard output when it is redirected (`bicraft --register | more`) and answer with
//! their exit code.
//!
//! When wgpu cannot open the window (no adapter, a lost device, no surface: eframe returns its
//! error before the app is created, so before the first frame), the app starts itself again once
//! with `--renderer gl` and ends with that run's exit code (G133). The file is opened while the
//! window is made: a failed start stops it, and it had only been read (no journal before the first
//! edit). The control channel starts once the window is there.
#![cfg_attr(windows, windows_subsystem = "windows")]
#![deny(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::unimplemented,
    clippy::todo,
    clippy::unreachable
)]

use std::ffi::OsString;
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};

use bicraft_desktop::prefs::FileStore;
use bicraft_desktop::unopened;
use bicraft_env::timings;
use bicraft_ui::prefs::Prefs;
use bicraft_ui::shell::PrefsStore;
use bicraft_ui::source::Server;

/// Gives back to the system the memory queries free, which the system's allocator keeps
/// (docs/dev/memory-and-files.md, "What the allocator keeps").
#[cfg(target_os = "linux")]
#[global_allocator]
static ALLOCATOR: mimalloc::MiMalloc = mimalloc::MiMalloc;

const USAGE: &str = "\
Usage: bicraft [FILE] [--lang TAG]
       bicraft --server URL --workspace ID [--lang TAG]
       bicraft [FILE] --render OUT.png [--size WxH] [--scale N] [--set JSON]
       bicraft --register | --unregister

  FILE              a .pbix, .pbit, .pbip (or a project folder) or .bim to open
  --lang TAG        the UI language (en, fr…; default: the one chosen in the app, else the
                    system's), also the language of the text Power BI generates in
                    visuals (auto titles, (Blank), Total)
  --server URL      a BIcraft server (bicraft-cli serve); the token comes from BICRAFT_SERVER_TOKEN
  --workspace ID    the workspace on that server
  --control PORT    the UI control channel for agents on 127.0.0.1:PORT (0: a free port; also
                    BICRAFT_CONTROL_PORT), its token in an owner-only file (docs/dev/interface.md)
  --control-file F  that file (also BICRAFT_CONTROL_FILE; default: control.json next to the
                    settings file)
  --renderer R      how the window is drawn: wgpu (the default: Direct3D 12, Metal or Vulkan) or
                    gl (OpenGL; also BICRAFT_RENDERER). When wgpu cannot open the window, the app
                    starts again once with gl by itself
  --play TIME       full screen, the report's pages one after the other in a loop, TIME each: 20s, 2m
                    or 1h (5s to 1h); Space pauses, Escape ends (docs/dev/interface.md)
  --render OUT.png  draws the window with no window, no GPU and no display, once the file is
                    open, its data computed and its page drawn, then quits (docs/dev/interface.md)
  --size WxH        the window's size in points for --render (default 1366x860)
  --scale N         pixels per point for --render (default 1)
  --set JSON        what to show first for --render: the control channel's ui.set params
                    ('{\"page\": \"Overview\", \"theme\": \"dark\", \"view\": \"model\"}')
  --register        Windows: Start menu shortcut and Open with entries, for this user only
  --unregister      Windows: removes them
  --help, -h        this help
  --version, -V     the version
";

#[derive(Debug, PartialEq)]
enum Startup {
    Help,
    Version,
    Register,
    Unregister,
    Run {
        file: Option<PathBuf>,
        server: Option<(String, String)>,
        lang: Option<String>,
        /// The control channel's port (`--control`) and token file.
        control: Option<u16>,
        control_file: Option<PathBuf>,
        /// `--renderer` (else `BICRAFT_RENDERER`, else wgpu).
        renderer: Option<Renderer>,
        /// `--play`: the seconds each page stays.
        play: Option<u32>,
    },
    /// `--render OUT`: the window drawn offscreen.
    Render {
        file: Option<PathBuf>,
        lang: Option<String>,
        out: PathBuf,
        opts: bicraft_desktop::headless::Options,
    },
}

/// How the window is drawn: eframe's wgpu renderer or its OpenGL one (glow).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Renderer {
    Wgpu,
    Gl,
}

impl Renderer {
    fn parse(s: &str) -> Result<Renderer, String> {
        match s.trim().to_ascii_lowercase().as_str() {
            "wgpu" => Ok(Renderer::Wgpu),
            "gl" | "opengl" => Ok(Renderer::Gl),
            _ => Err(format!("the renderer is wgpu or gl, not `{s}`")),
        }
    }

    /// The renderer of `--renderer`, else of `BICRAFT_RENDERER` (`env`; blank: unset), else wgpu.
    fn chosen(flag: Option<Renderer>, env: Option<&str>) -> Result<Renderer, String> {
        match (flag, env.filter(|s| !s.trim().is_empty())) {
            (Some(r), _) => Ok(r),
            (None, Some(v)) => Renderer::parse(v).map_err(|e| format!("BICRAFT_RENDERER: {e}")),
            (None, None) => Ok(Renderer::Wgpu),
        }
    }

    fn eframe(self) -> eframe::Renderer {
        match self {
            Renderer::Wgpu => eframe::Renderer::Wgpu,
            Renderer::Gl => eframe::Renderer::Glow,
        }
    }
}

/// Whether a failed start of the window runs the app again with OpenGL: wgpu's own error
/// (`wgpu_error`: adapter, device or surface) before the app was created, so before its first
/// frame. Never after an OpenGL start, so the restarted run (`--renderer gl`) cannot loop, and
/// never once the app ran: a later error ends the app as before.
fn falls_back(renderer: Renderer, wgpu_error: bool, app_created: bool) -> bool {
    renderer == Renderer::Wgpu && wgpu_error && !app_created
}

/// The restarted run's arguments: this run's, then `--renderer gl` (the last `--renderer` wins).
fn gl_args(args: impl IntoIterator<Item = OsString>) -> Vec<OsString> {
    let mut v: Vec<OsString> = args.into_iter().collect();
    v.push("--renderer".into());
    v.push("gl".into());
    v
}

fn startup(args: impl IntoIterator<Item = String>) -> Result<Startup, String> {
    let mut file = None;
    let mut url = None;
    let mut workspace = None;
    let mut lang = None;
    let mut control = None;
    let mut control_file = None;
    let mut renderer = None;
    let mut play = None;
    let mut render = None;
    let mut opts = bicraft_desktop::headless::Options::default();
    let mut render_opt = false;
    let mut args = args.into_iter();
    while let Some(a) = args.next() {
        let mut value = |flag: &str| args.next().ok_or_else(|| format!("{flag} needs a value"));
        match a.as_str() {
            "--help" | "-h" => return Ok(Startup::Help),
            "--version" | "-V" => return Ok(Startup::Version),
            "--register" => return Ok(Startup::Register),
            "--unregister" => return Ok(Startup::Unregister),
            "--lang" => lang = Some(value("--lang")?),
            "--server" => url = Some(value("--server")?),
            "--workspace" => workspace = Some(value("--workspace")?),
            "--control" => control = Some(port(&value("--control")?)?),
            "--control-file" => control_file = Some(PathBuf::from(value("--control-file")?)),
            "--renderer" => {
                renderer =
                    Some(Renderer::parse(&value("--renderer")?).map_err(|e| format!("--renderer: {e}"))?)
            }
            "--play" => {
                let v = value("--play")?;
                let secs = bicraft_ui::play::duration(&v);
                play = Some(secs.ok_or_else(|| format!("--play needs a time (20s, 2m, 1h), not `{v}`"))?);
            }
            "--render" => render = Some(PathBuf::from(value("--render")?)),
            "--size" => {
                opts.size = bicraft_desktop::headless::size(&value("--size")?)?;
                render_opt = true;
            }
            "--scale" => {
                let v = value("--scale")?;
                opts.scale = v
                    .trim()
                    .parse()
                    .map_err(|_| format!("--scale needs a number (1, 2), not `{v}`"))?;
                render_opt = true;
            }
            "--set" => {
                let v = value("--set")?;
                let set: serde_json::Value =
                    serde_json::from_str(&v).map_err(|e| format!("--set needs a JSON object: {e}"))?;
                if !set.is_object() {
                    return Err("--set needs a JSON object (ui.set's params)".into());
                }
                opts.set = Some(set);
                render_opt = true;
            }
            s if s.starts_with("--") => return Err(format!("unknown option {s}")),
            _ => {
                if file.replace(PathBuf::from(&a)).is_some() {
                    return Err("bicraft opens one FILE".into());
                }
            }
        }
    }
    let server = match (url, workspace) {
        (Some(u), Some(w)) => Some((u, w)),
        (None, None) => None,
        _ => return Err("--server and --workspace go together".into()),
    };
    if server.is_some() && file.is_some() {
        return Err("give a FILE or a --server, not both".into());
    }
    if let Some(out) = render {
        if server.is_some()
            || control.is_some()
            || control_file.is_some()
            || renderer.is_some()
            || play.is_some()
        {
            return Err("--render draws a FILE: no --server, --control, --renderer or --play".into());
        }
        return Ok(Startup::Render {
            file,
            lang,
            out,
            opts,
        });
    }
    if render_opt {
        return Err("--size, --scale and --set go with --render".into());
    }
    Ok(Startup::Run {
        file,
        server,
        lang,
        control,
        control_file,
        renderer,
        play,
    })
}

fn port(s: &str) -> Result<u16, String> {
    s.trim()
        .parse()
        .map_err(|_| format!("--control needs a port number (0-65535), not `{s}`"))
}

fn main() -> ExitCode {
    timings::mark("process started");
    bicraft_http::install_crypto_provider();
    // what does not fit in this machine's or container's memory is refused, not killed
    bicraft_mem::follow_system();
    #[cfg(target_os = "linux")]
    bicraft_mem::set_give_back(|| mimalloc::collect(true));
    // the proxy of File > Options > Network
    bicraft_engine::network::follow_saved();
    let start = match startup(std::env::args().skip(1)) {
        Ok(s) => s,
        Err(e) => {
            unopened::say(&format!("{e}\n\n{USAGE}"), false);
            return ExitCode::from(2);
        }
    };
    let (file, server, lang, control, control_file, renderer, play) = match start {
        Startup::Help => {
            print!("{USAGE}");
            return ExitCode::SUCCESS;
        }
        Startup::Version => {
            println!("bicraft {}", env!("CARGO_PKG_VERSION"));
            return ExitCode::SUCCESS;
        }
        Startup::Register => {
            let exe = std::env::current_exe().and_then(std::path::absolute);
            let r = exe
                .map_err(|e| e.to_string())
                .and_then(|exe| bicraft_desktop::register::register(&exe));
            return report(r, "registered");
        }
        Startup::Unregister => return report(bicraft_desktop::register::unregister(), "removed"),
        Startup::Render {
            file,
            lang,
            out,
            opts,
        } => return render(file, lang, &out, &opts),
        Startup::Run {
            file,
            server,
            lang,
            control,
            control_file,
            renderer,
            play,
        } => (file, server, lang, control, control_file, renderer, play),
    };
    let renderer = match Renderer::chosen(renderer, bicraft_env::var("BICRAFT_RENDERER").ok().as_deref()) {
        Ok(r) => r,
        Err(e) => {
            unopened::say(&bicraft_env::files::plain(&e), control.is_some());
            return ExitCode::from(2);
        }
    };
    // the control channel: the flag, else BICRAFT_CONTROL_PORT
    let control = match control.map(Ok).or_else(|| {
        bicraft_env::var("BICRAFT_CONTROL_PORT")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .map(|s| port(&s))
    }) {
        None => None,
        Some(Ok(p)) => Some(p),
        Some(Err(e)) => {
            unopened::say(&format!("BICRAFT_CONTROL_PORT: {e}"), true);
            return ExitCode::from(2);
        }
    };
    let by_program = control.is_some();
    let control_file = control_file
        .or_else(|| bicraft_env::var_os("BICRAFT_CONTROL_FILE").map(PathBuf::from))
        .or_else(bicraft_desktop::control::default_file);
    let lang_given = lang.is_some();
    let lang = lang
        .or_else(bicraft_desktop::os_tag)
        .unwrap_or_else(|| "en-US".into());
    // M's local clock (`DateTime.LocalNow()`): the machine's time zone, read at each
    // evaluation, as in Desktop (docs/formats/data-sources.md, "Clock")
    bicraft_engine::set_local_clock(bicraft_engine::LocalClock::Zone(std::sync::Arc::new(
        bicraft_locale::calendar::machine_offset_minutes,
    )));
    #[cfg(target_os = "linux")]
    if let Err(e) = bicraft_desktop::window_libs::check(renderer == Renderer::Gl) {
        bicraft_desktop::window_libs::exec_bundled();
        unopened::say(&bicraft_env::files::plain(&e), by_program);
        return ExitCode::FAILURE;
    }
    let mut viewport = egui::ViewportBuilder::default()
        .with_title("BIcraft")
        .with_app_id(if cfg!(windows) {
            bicraft_desktop::register::APP_ID
        } else {
            bicraft_desktop::register::DESKTOP_ID
        })
        .with_inner_size([1366.0, 860.0])
        .with_min_inner_size([640.0, 420.0])
        .with_drag_and_drop(true);
    // the logo the user chose, from the first frame on (the taskbar and the Dock take it here only)
    let logo = bicraft_desktop::prefs::default_path()
        .map(|p| Prefs::from_json(&FileStore(p).load()).logo)
        .unwrap_or_default();
    if let Some(icon) = logo.window_icon(bicraft_ui::logo::WINDOW_PX) {
        viewport = viewport.with_icon(icon);
    }
    let mut options = eframe::NativeOptions {
        viewport,
        renderer: renderer.eframe(),
        ..Default::default()
    };
    let graphics = bicraft_desktop::graphics::settings(&mut options);
    // the formatting options of every visual type come from more than 1 MB of schema, read at the
    // first use: before a file's first snapshot or the Format pane has to wait for them
    let formatting = std::thread::Builder::new().name("bicraft-formatting".into());
    let _ = bicraft_env::threads::let_go(formatting, || {
        bicraft_visuals::visual_types();
        timings::mark("visual types' formatting read");
    });
    if control.is_some() && control_file.is_none() {
        unopened::say(
            "control channel: no place for the token file: give --control-file",
            by_program,
        );
        return ExitCode::FAILURE;
    }
    // the file is read and its first page computed on their own threads while the window and its
    // renderer are made; the control channel is made after them: a start that fails, and runs
    // again with OpenGL, has bound no port, and drops the app, which stops reading
    let window: Arc<OnceLock<egui::Context>> = Arc::new(OnceLock::new());
    let mut app = new_app((&lang, lang_given), file, server, &window);
    if bicraft_locale::calendar::zone_not_found().is_some() {
        app.error = Some(
            app.lang
                .t(
                    "The TZ variable names no time zone: dates and hours are those of UTC",
                    "La variable TZ ne nomme aucun fuseau horaire : les dates et les heures sont celles d'UTC",
                )
                .to_string(),
        );
    }
    app.play.asked = play.map(|secs| bicraft_ui::play::Asked {
        secs: Some(secs),
        ..Default::default()
    });
    app.start(&wake(&window));
    timings::mark("window asked for");
    let created = Arc::new(AtomicBool::new(false));
    let made = Arc::clone(&created);
    let r = eframe::run_native(
        "BIcraft",
        options,
        Box::new(move |cc| {
            made.store(true, Ordering::SeqCst);
            timings::mark("window and graphics device ready");
            graphics.done();
            let _ = window.set(cc.egui_ctx.clone());
            let control = match control {
                None => None,
                Some(p) => Some(
                    start_control(&mut app, p, control_file.as_deref(), &window)
                        .map_err(|e| format!("control channel: {e}"))?,
                ),
            };
            Ok(Box::new(App {
                ui: app,
                _control: control,
            }))
        }),
    );
    // (the window is gone: nobody waits for this)
    bicraft_desktop::local::finish(std::time::Duration::from_secs(1));
    match r {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            let wgpu = matches!(e, eframe::Error::Wgpu(_));
            if falls_back(renderer, wgpu, created.load(Ordering::SeqCst)) {
                return restart_with_gl(&e, by_program);
            }
            #[cfg(target_os = "linux")]
            if matches!(e, eframe::Error::WinitEventLoop(_)) && !created.load(Ordering::SeqCst) {
                let why = bicraft_desktop::window_libs::no_window(&e.to_string(), |n| std::env::var(n).ok());
                unopened::say(&why, by_program);
                return ExitCode::FAILURE;
            }
            let why = bicraft_env::files::plain(&e.to_string()).to_string();
            #[cfg(target_os = "linux")]
            let why = if matches!(e, eframe::Error::Glutin(_) | eframe::Error::NoGlutinConfigs(..)) {
                format!("{why}\n{}", bicraft_desktop::window_libs::GRAPHICS_HINT)
            } else {
                why
            };
            unopened::say(&why, by_program);
            ExitCode::FAILURE
        }
    }
}

/// Asks for a frame of `window`; before it is there, nothing: its first frame takes in all that
/// was sent.
fn wake(window: &Arc<OnceLock<egui::Context>>) -> Arc<dyn Fn() + Send + Sync> {
    let window = Arc::clone(window);
    Arc::new(move || {
        if let Some(ctx) = window.get() {
            ctx.request_repaint();
        }
    })
}

/// The app in the native shell, in `lang` (whatever the settings say when `lang_given`), with `file` or `server` open; the system's high
/// contrast sets its first theme and is followed while it runs (a repaint of `window`).
fn new_app(
    (lang, lang_given): (&str, bool),
    file: Option<PathBuf>,
    server: Option<(String, String)>,
    window: &Arc<OnceLock<egui::Context>>,
) -> bicraft_ui::App {
    let mut shell = bicraft_desktop::shell(bicraft_desktop::prefs::default_path());
    shell.lang_given = lang_given;
    shell.system_high_contrast = bicraft_desktop::contrast::system_high_contrast();
    shell.system_contrast = Some(bicraft_desktop::contrast::watch(
        shell.system_high_contrast,
        wake(window),
    ));
    let mut app = bicraft_desktop::App::new(lang, shell);
    if let Some(f) = file {
        app.open_path(&f);
    } else if let Some((url, workspace)) = server {
        app.open_server(Server {
            url,
            workspace,
            token: bicraft_env::var("BICRAFT_SERVER_TOKEN").unwrap_or_default(),
        });
    }
    app
}

/// wgpu could not open the window (`wgpu`): runs this program again with the same arguments and
/// `--renderer gl`, and ends with its exit code (1 when it has none, a signal). winit makes one
/// event loop per process, so OpenGL needs a new process.
fn restart_with_gl(wgpu: &eframe::Error, by_program: bool) -> ExitCode {
    eprintln!("bicraft: wgpu could not open the window ({wgpu}); starting again with OpenGL (--renderer gl)");
    let run = std::env::current_exe().and_then(|exe| {
        std::process::Command::new(exe)
            .args(gl_args(std::env::args_os().skip(1)))
            .status()
    });
    match run {
        Ok(s) if s.success() => ExitCode::SUCCESS,
        Ok(s) => {
            let why = format!("the OpenGL run ended with {s}; wgpu had failed with: {wgpu}");
            // that run said itself why it stopped, unless it was ended
            if s.code().is_some() {
                eprintln!("bicraft: {why}");
            } else {
                unopened::say(&why, by_program);
            }
            ExitCode::from(
                s.code()
                    .and_then(|c| u8::try_from(c).ok())
                    .filter(|c| *c != 0)
                    .unwrap_or(1),
            )
        }
        Err(e) => {
            unopened::say(
                &format!("cannot start again with OpenGL: {e}; wgpu had failed with: {wgpu}"),
                by_program,
            );
            ExitCode::FAILURE
        }
    }
}

/// Starts the control channel on `port`, attached to the app, its token written to `file`; the
/// address and the file go to stderr (never the token).
fn start_control(
    app: &mut bicraft_ui::App,
    port: u16,
    file: Option<&std::path::Path>,
    window: &Arc<OnceLock<egui::Context>>,
) -> Result<bicraft_desktop::control::Server, String> {
    use bicraft_desktop::control;
    let file = file.ok_or("no place for the token file: give --control-file")?;
    let (tx, rx) = std::sync::mpsc::sync_channel(bicraft_ui::control::MAX_QUEUED);
    let server = control::start(port, tx, wake(window), control::Limits::default())
        .map_err(|e| format!("cannot listen on 127.0.0.1:{port}: {e}"))?;
    server
        .write_file(file)
        .map_err(|e| format!("{}: {e}", file.display()))?;
    app.control.attach(rx);
    eprintln!(
        "bicraft: control channel on {} (token in {})",
        server.addr(),
        file.display()
    );
    Ok(server)
}

/// `--render`: the app with no settings file and no recovery journal, its pages drawn with the
/// bundled fonts on the window's thread (the same pixels on every machine, but for characters
/// only a font of the computer has), drawn offscreen.
fn render(
    file: Option<PathBuf>,
    lang: Option<String>,
    out: &std::path::Path,
    opts: &bicraft_desktop::headless::Options,
) -> ExitCode {
    let lang = lang.unwrap_or_else(|| "en-US".into());
    let mut app = bicraft_desktop::app_with(&lang, None, None).with_sync_render();
    if let Some(f) = &file {
        app.open_path(f);
    }
    let r = bicraft_desktop::headless::render(&mut app, opts).and_then(|(png, [w, h])| {
        std::fs::write(out, &png).map_err(|e| format!("{}: {e}", out.display()))?;
        Ok(format!("{} ({w}×{h} pixels, {} bytes)", out.display(), png.len()))
    });
    match r {
        Ok(done) => {
            println!("rendered: {done}");
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("bicraft: --render: {}", bicraft_env::files::plain(&e));
            ExitCode::FAILURE
        }
    }
}

fn report(r: Result<Vec<String>, String>, verb: &str) -> ExitCode {
    match r {
        Ok(done) => {
            if done.is_empty() {
                println!("bicraft: nothing to do");
            }
            for d in done {
                println!("{verb}: {d}");
            }
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("bicraft: {}", bicraft_env::files::plain(&e));
            ExitCode::FAILURE
        }
    }
}

/// The app, and its control channel while it runs.
struct App {
    ui: bicraft_ui::App,
    _control: Option<bicraft_desktop::control::Server>,
}

impl eframe::App for App {
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.ui.logic(ctx);
    }
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.ui.ui(ui);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(a: &[&str]) -> Result<Startup, String> {
        startup(a.iter().map(|s| s.to_string()))
    }

    #[test]
    fn arguments() {
        assert_eq!(args(&["-h"]), Ok(Startup::Help));
        assert_eq!(args(&["x.pbix", "--version"]), Ok(Startup::Version));
        assert_eq!(args(&["--register"]), Ok(Startup::Register));
        assert_eq!(
            args(&["x.pbix", "--lang", "fr"]),
            Ok(Startup::Run {
                file: Some(PathBuf::from("x.pbix")),
                server: None,
                lang: Some("fr".into()),
                control: None,
                control_file: None,
                renderer: None,
                play: None,
            })
        );
        assert!(matches!(
            args(&["x.pbix", "--play", "2m"]),
            Ok(Startup::Run { play: Some(120), .. })
        ));
        assert!(args(&["x.pbix", "--play", "soon"]).is_err());
        assert!(args(&["x.pbix", "--play"]).is_err());
        assert!(matches!(
            args(&["x.pbix", "--control", "0", "--control-file", "c.json"]),
            Ok(Startup::Run {
                control: Some(0),
                control_file: Some(_),
                ..
            })
        ));
        assert!(args(&["--control"]).is_err());
        assert!(args(&["--control", "x"]).is_err());
        assert!(args(&["--control", "70000"]).is_err());
        assert!(matches!(
            args(&["--server", "https://h", "--workspace", "a"]),
            Ok(Startup::Run { server: Some(_), .. })
        ));
        assert!(args(&["--server", "https://h"]).is_err());
        assert!(args(&["a.pbix", "b.pbix"]).is_err());
        assert!(args(&["--lang"]).is_err());
        assert!(args(&["--nope"]).is_err());
        assert!(args(&["a.pbix", "--server", "u", "--workspace", "w"]).is_err());
        let r = args(&[
            "a.pbix",
            "--render",
            "o.png",
            "--size",
            "800x600",
            "--scale",
            "2",
            "--set",
            r#"{"page": 1}"#,
        ]);
        let Ok(Startup::Render { out, opts, .. }) = r else {
            panic!("{r:?}")
        };
        assert_eq!(out, PathBuf::from("o.png"));
        assert_eq!((opts.size, opts.scale), ([800.0, 600.0], 2.0));
        assert!(opts.set.is_some());
        assert!(args(&["a.pbix", "--size", "800x600"]).is_err());
        assert!(args(&["a.pbix", "--render", "o.png", "--size", "800"]).is_err());
        assert!(args(&["a.pbix", "--render", "o.png", "--set", "[1]"]).is_err());
        assert!(args(&["a.pbix", "--render", "o.png", "--control", "0"]).is_err());
        assert!(args(&["a.pbix", "--render", "o.png", "--renderer", "gl"]).is_err());
    }

    #[test]
    fn the_renderer_comes_from_the_flag_then_the_variable() {
        let renderer = |a: &[&str]| match args(a) {
            Ok(Startup::Run { renderer, .. }) => Ok(renderer),
            other => Err(format!("{other:?}")),
        };
        assert_eq!(renderer(&["x.pbix"]), Ok(None));
        assert_eq!(renderer(&["--renderer", "gl"]), Ok(Some(Renderer::Gl)));
        assert_eq!(renderer(&["--renderer", "OpenGL"]), Ok(Some(Renderer::Gl)));
        assert_eq!(
            renderer(&["--renderer", "wgpu", "x.pbix"]),
            Ok(Some(Renderer::Wgpu))
        );
        assert!(args(&["--renderer"]).is_err());
        assert!(args(&["--renderer", "vulkan"]).is_err());
        // the flag over the variable, the variable over the default; a blank variable is unset
        let gl = Some(Renderer::Gl);
        assert_eq!(Renderer::chosen(gl, Some("wgpu")), Ok(Renderer::Gl));
        assert_eq!(Renderer::chosen(None, Some(" gl ")), Ok(Renderer::Gl));
        assert_eq!(Renderer::chosen(None, Some(" ")), Ok(Renderer::Wgpu));
        assert_eq!(Renderer::chosen(None, None), Ok(Renderer::Wgpu));
        let bad = Renderer::chosen(None, Some("dx9"));
        assert!(
            bad.as_ref().is_err_and(|e| e.contains("BICRAFT_RENDERER")),
            "{bad:?}"
        );
        // the flag wins even over a variable that would be refused
        assert_eq!(Renderer::chosen(gl, Some("dx9")), Ok(Renderer::Gl));
    }

    #[test]
    fn only_a_wgpu_error_before_the_app_runs_starts_again_with_opengl_once() {
        // wgpu fails before the first frame (no adapter, a lost device, no surface): restart
        assert!(falls_back(Renderer::Wgpu, true, false));
        // the restarted run is OpenGL: its failure ends the app, no second restart
        assert!(!falls_back(Renderer::Gl, true, false));
        assert!(!falls_back(Renderer::Gl, false, false));
        // a wgpu error once the app was created (after its first frame): no restart
        assert!(!falls_back(Renderer::Wgpu, true, true));
        // another error (the event loop, the app's own start): no restart
        assert!(!falls_back(Renderer::Wgpu, false, false));
        // the restart keeps the arguments and asks for OpenGL, over an earlier --renderer wgpu
        let first = ["Sales.pbip", "--renderer", "wgpu", "--control", "0"];
        let again: Vec<String> = gl_args(first.iter().map(OsString::from))
            .into_iter()
            .filter_map(|a| a.into_string().ok())
            .collect();
        let Ok(Startup::Run {
            file,
            control,
            renderer,
            ..
        }) = startup(again)
        else {
            panic!("the restart's arguments do not parse")
        };
        assert_eq!(file, Some(PathBuf::from("Sales.pbip")));
        assert_eq!(control, Some(0));
        assert_eq!(renderer, Some(Renderer::Gl));
        assert!(!falls_back(Renderer::Gl, true, false));
    }
}
