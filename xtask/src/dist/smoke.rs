//! Checks run from an extracted release archive: `--version` of both programs, a model generated
//! and validated, the desktop app's offscreen render of it, an MCP `initialize` + `tools/list`
//! over stdio, the install script into a scratch folder, the `.pbiviz` visuals, and on macOS
//! (with `BICRAFT_SMOKE_WINDOW=1`) the desktop app in a real window, driven through its control
//! channel; on Linux, the AppImage next to the archive (both programs through it, the libraries it
//! carries, and its window when `Xvfb` is installed, see `appimage_checks`).
//!
//! The archive is extracted with the operating system's own `tar` (Windows' bsdtar reads zip),
//! as a user would, not with the library that wrote it.

use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::Duration;

use super::{Target, libs};

/// How long the MCP server may take to answer one request.
const MCP_TIMEOUT: Duration = Duration::from_secs(60);

pub fn run(
    t: Target,
    archive: &Path,
    appimage: Option<&Path>,
    out: &Path,
    top: &str,
    version: &str,
) -> Result<(), String> {
    let scratch = out.join(format!(".smoke-{}", t.label()));
    if scratch.exists() {
        std::fs::remove_dir_all(&scratch).map_err(|e| format!("smoke: {}: {e}", scratch.display()))?;
    }
    std::fs::create_dir_all(&scratch).map_err(|e| format!("smoke: {}: {e}", scratch.display()))?;
    let result = checks(t, archive, &scratch, top, version).and_then(|proj| match appimage {
        Some(image) => appimage_checks(image, &scratch, &proj, version),
        None => Ok(()),
    });
    match &result {
        Ok(()) => {
            let _ = std::fs::remove_dir_all(&scratch);
            eprintln!("smoke ({}): all checks passed", t.label());
        }
        Err(_) => eprintln!("smoke ({}): scratch kept in {}", t.label(), scratch.display()),
    }
    result
}

/// The checks of the archive; returns the generated project's folder.
fn checks(t: Target, archive: &Path, scratch: &Path, top: &str, version: &str) -> Result<PathBuf, String> {
    let mut tar = Command::new(tar_program());
    tar.arg(if t == Target::Windows { "-xf" } else { "-xzf" })
        .arg(archive)
        .arg("-C")
        .arg(scratch);
    expect_ok(tar, "extract")?;
    let dir = scratch.join(top);
    let bin = dir.join(t.bin_dir());
    let cli = bin.join(t.cli());
    let app = bin.join(t.app());

    // 1. --version of both programs
    let line = stdout_of(Command::new(&cli).arg("--version"), "bicraft-cli --version")?;
    if !line.starts_with(&format!("bicraft-cli {version}")) {
        return Err(format!("smoke: bicraft-cli --version printed `{line}`"));
    }
    eprintln!("smoke: {line}");
    let app_line = stdout_of(Command::new(&app).arg("--version"), "bicraft --version")?;
    if app_line != format!("bicraft {version}") {
        return Err(format!("smoke: bicraft --version printed `{app_line}`"));
    }
    eprintln!("smoke: {app_line}");

    // 2. a generated project, validated.
    let proj = scratch.join("project");
    let mut c = Command::new(&cli);
    c.arg("new-project").arg(&proj).arg("Smoke");
    stdout_of(&mut c, "new-project")?;
    let model = proj.join("Smoke.SemanticModel");
    let report = stdout_of(
        Command::new(&cli).arg("validate-model").arg(&model),
        "validate-model",
    )?;
    let v: serde_json::Value =
        serde_json::from_str(&report).map_err(|e| format!("smoke: validate-model output: {e}"))?;
    if v.get("valid") != Some(&serde_json::Value::Bool(true)) {
        return Err(format!("smoke: validate-model: {report}"));
    }
    eprintln!("smoke: validate-model ok");

    // 3. the desktop app opens that project and draws its window offscreen (no display, no GPU)
    let shot = scratch.join("app.png");
    stdout_of(
        Command::new(&app)
            .arg(proj.join("Smoke.pbip"))
            .arg("--render")
            .arg(&shot)
            .args(["--size", "800x500"]),
        "bicraft --render",
    )?;
    let png = std::fs::read(&shot).map_err(|e| format!("smoke: {}: {e}", shot.display()))?;
    if !png.starts_with(b"\x89PNG\r\n\x1a\n") {
        return Err(format!("smoke: {} is not a PNG", shot.display()));
    }
    eprintln!("smoke: bicraft --render ok ({} bytes)", png.len());

    // 4. MCP handshake over stdio.
    mcp(&cli, version)?;

    // 5. The install script, into a scratch folder (a prefix on Linux and macOS).
    let dest = scratch.join("installed");
    let mut c = match t {
        Target::Windows => {
            let mut c = Command::new("powershell.exe");
            c.args([
                "-NoProfile",
                "-NonInteractive",
                "-ExecutionPolicy",
                "Bypass",
                "-File",
            ])
            .arg(dir.join("install.ps1"))
            .arg("-Destination")
            .arg(&dest);
            c
        }
        Target::Linux | Target::MacArm64 | Target::MacX64 => {
            let mut c = Command::new("sh");
            c.arg(dir.join("install.sh")).arg(&dest);
            c
        }
    };
    let said = stdout_of(&mut c, "install script")?;
    let installed_bin = dest.join(t.bin_dir());
    let installed = stdout_of(
        Command::new(installed_bin.join(t.cli())).arg("--version"),
        "installed bicraft-cli --version",
    )?;
    let installed_app = stdout_of(
        Command::new(installed_bin.join(t.app())).arg("--version"),
        "installed bicraft --version",
    )?;
    if installed != line || installed_app != app_line || !said.contains(&line) {
        return Err(format!("smoke: install script output:\n{said}"));
    }
    if t == Target::Linux {
        // the menu entry runs the installed app by its absolute path; the icon and types are there
        let entry = dest.join(format!("share/applications/{}.desktop", super::APP_ID));
        let text = std::fs::read_to_string(&entry).map_err(|e| format!("smoke: {}: {e}", entry.display()))?;
        let exec = format!("Exec=\"{}\" %f", installed_bin.join(t.app()).display());
        if !text.lines().any(|l| l == exec) {
            return Err(format!("smoke: {} has no `{exec}`:\n{text}", entry.display()));
        }
        for f in [
            format!("share/icons/hicolor/256x256/apps/{}.png", super::APP_ID),
            format!("share/mime/packages/{}.xml", super::APP_ID),
            format!("share/metainfo/{}.metainfo.xml", super::APP_ID),
            "share/doc/bicraft/README.md".to_owned(),
            "share/bicraft/visuals/README.md".to_owned(),
        ] {
            if !dest.join(&f).is_file() {
                return Err(format!("smoke: the install script did not install {f}"));
            }
        }
    }
    if matches!(t, Target::MacArm64 | Target::MacX64) {
        // the application, in the archive and installed: the program Finder starts, then what describes it
        for at in [&dir, &dest.join("Applications")] {
            let program = at.join(super::macapp::PROGRAM);
            let said = stdout_of(Command::new(&program).arg("--version"), "BIcraft.app --version")?;
            if said != app_line {
                return Err(format!("smoke: {} --version printed `{said}`", program.display()));
            }
            let mut c = Command::new("plutil");
            c.arg("-lint")
                .arg(at.join(super::macapp::BUNDLE).join("Contents/Info.plist"));
            expect_ok(c, "plutil -lint")?;
        }
        for f in ["share/doc/bicraft/README.md", "share/bicraft/visuals/README.md"] {
            if !dest.join(f).is_file() {
                return Err(format!("smoke: the install script did not install {f}"));
            }
        }
    }
    eprintln!("smoke: install script ok");

    // 6. BIcraft's visuals (M12.5): `.pbiviz` packages next to their README.
    let visuals = dir.join(t.visuals_dir());
    let packages: Vec<PathBuf> = std::fs::read_dir(&visuals)
        .map_err(|e| format!("smoke: {}: {e}", visuals.display()))?
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "pbiviz"))
        .collect();
    if packages.is_empty() || !visuals.join("README.md").is_file() {
        return Err(format!(
            "smoke: {} has no .pbiviz or no README.md",
            visuals.display()
        ));
    }
    for p in &packages {
        let head = std::fs::read(p).map_err(|e| format!("smoke: {}: {e}", p.display()))?;
        if !head.starts_with(b"PK") {
            return Err(format!("smoke: {} is not a .pbiviz package", p.display()));
        }
    }
    eprintln!("smoke: {} visuals ok", packages.len());

    // 7. macOS: the desktop app in a real window, driven through its control channel
    if !matches!(t, Target::MacArm64 | Target::MacX64) {
        eprintln!("smoke: window check of the archive skipped (macOS only)");
    } else if std::env::var_os(WINDOW_VAR).is_none_or(|v| v != "1") {
        eprintln!("smoke: window check skipped ({WINDOW_VAR}=1 runs it where a window can be shown)");
    } else {
        window(Command::new(&app), &cli, &scratch.join("window"))?;
    }
    Ok(proj)
}

/// The Linux AppImage, run with `--appimage-extract-and-run` (no FUSE on CI runners): the desktop
/// app's `--version` and offscreen render of `proj`, the CLI's `--version` through `cli`, and
/// `validate-model` through a link named `bicraft-cli`. Then, extracted, the bundled libraries and
/// the window ([`bundled_libraries`], [`appimage_windows`]).
fn appimage_checks(image: &Path, scratch: &Path, proj: &Path, version: &str) -> Result<(), String> {
    const EXTRACT: &str = "--appimage-extract-and-run";
    let app_line = stdout_of(
        Command::new(image).args([EXTRACT, "--version"]),
        "AppImage --version",
    )?;
    if app_line != format!("bicraft {version}") {
        return Err(format!("smoke: AppImage --version printed `{app_line}`"));
    }
    let cli_line = stdout_of(
        Command::new(image).args([EXTRACT, "cli", "--version"]),
        "AppImage cli --version",
    )?;
    if !cli_line.starts_with(&format!("bicraft-cli {version}")) {
        return Err(format!("smoke: AppImage cli --version printed `{cli_line}`"));
    }
    eprintln!("smoke: AppImage runs `{app_line}` and `{cli_line}`");
    #[cfg(unix)]
    {
        let link = scratch.join("bicraft-cli");
        std::os::unix::fs::symlink(image, &link).map_err(|e| format!("smoke: {}: {e}", link.display()))?;
        let report = stdout_of(
            Command::new(&link)
                .arg(EXTRACT)
                .arg("validate-model")
                .arg(proj.join("Smoke.SemanticModel")),
            "AppImage as bicraft-cli validate-model",
        )?;
        let v: serde_json::Value =
            serde_json::from_str(&report).map_err(|e| format!("smoke: AppImage validate-model: {e}"))?;
        if v.get("valid") != Some(&serde_json::Value::Bool(true)) {
            return Err(format!("smoke: AppImage as bicraft-cli validate-model: {report}"));
        }
        eprintln!("smoke: AppImage called as bicraft-cli ok");
    }
    let shot = scratch.join("appimage.png");
    stdout_of(
        Command::new(image)
            .arg(EXTRACT)
            .arg(proj.join("Smoke.pbip"))
            .arg("--render")
            .arg(&shot)
            .args(["--size", "800x500"]),
        "AppImage --render",
    )?;
    let png = std::fs::read(&shot).map_err(|e| format!("smoke: {}: {e}", shot.display()))?;
    if !png.starts_with(b"\x89PNG\r\n\x1a\n") {
        return Err(format!("smoke: {} is not a PNG", shot.display()));
    }
    eprintln!("smoke: AppImage --render ok");
    let mut c = Command::new(image);
    c.arg("--appimage-extract").current_dir(scratch);
    expect_ok(c, "AppImage --appimage-extract")?;
    let root = scratch.join("squashfs-root");
    bundled_libraries(&root)?;
    appimage_windows(&root, scratch)
}

/// Every library of [`libs::LIBRARIES`] is loaded from the AppImage by the app's copy that uses
/// them: the dynamic loader's own trace (`LD_DEBUG=libs`) of a start in an X11 session, then a
/// Wayland one, whose servers do not exist, so no window opens.
fn bundled_libraries(root: &Path) -> Result<(), String> {
    let mut trace = String::new();
    for (var, value, renderer) in [
        ("DISPLAY", ":bicraft-smoke", "wgpu"),
        ("WAYLAND_DISPLAY", "bicraft-smoke", "gl"),
    ] {
        let o = Command::new(root.join(libs::APP))
            .args(["--renderer", renderer])
            .env_remove("DISPLAY")
            .env_remove("WAYLAND_DISPLAY")
            .env_remove("WAYLAND_SOCKET")
            .env(var, value)
            .env("LD_DEBUG", "libs")
            .stdin(Stdio::null())
            .output()
            .map_err(|e| format!("smoke: {}: {e}", libs::APP))?;
        trace.push_str(&String::from_utf8_lossy(&o.stderr));
    }
    let missing = not_loaded(&trace);
    if !missing.is_empty() {
        let said: Vec<&str> = trace.lines().filter(|l| !is_trace(l)).collect();
        return Err(format!(
            "smoke: AppImage: not loaded from {}: {}\n{}",
            libs::DIR,
            missing.join(", "),
            said.join("\n")
        ));
    }
    eprintln!("smoke: AppImage: its {} libraries load", libs::LIBRARIES.len());
    Ok(())
}

/// The bundled libraries that `trace` does not show starting from the AppImage's folder.
fn not_loaded(trace: &str) -> Vec<&'static str> {
    let folder = libs::DIR.rsplit('/').next().unwrap_or_default();
    libs::LIBRARIES
        .iter()
        .map(|l| l.soname)
        .filter(|soname| {
            let end = format!("/{folder}/{soname}");
            !trace
                .lines()
                .any(|l| l.contains("calling init: ") && l.trim_end().ends_with(&end))
        })
        .collect()
}

/// A line of the loader's trace: the process id, a colon and a tab.
fn is_trace(line: &str) -> bool {
    line.trim_start()
        .split_once(":\t")
        .is_some_and(|(pid, _)| pid.bytes().all(|b| b.is_ascii_digit()))
}

/// The AppImage's app in a real window under `Xvfb`, when it is on `PATH`: through `AppRun`, then
/// the copy that uses the bundled libraries, which `AppRun` reaches only where the system lacks one.
fn appimage_windows(root: &Path, scratch: &Path) -> Result<(), String> {
    let Some(server) = Xvfb::start()? else {
        eprintln!("smoke: AppImage window check skipped (Xvfb is not on PATH)");
        return Ok(());
    };
    for (program, name) in [("AppRun", "window-apprun"), (libs::APP, "window-bundled")] {
        let dir = scratch.join(name);
        let mut app = Command::new(root.join(program));
        app.env("DISPLAY", &server.display)
            .env_remove("WAYLAND_DISPLAY")
            .env_remove("WAYLAND_SOCKET");
        // not this user's settings, recent files and recovery journals
        for var in ["XDG_CONFIG_HOME", "XDG_STATE_HOME", "XDG_CACHE_HOME"] {
            app.env(var, dir.join("home"));
        }
        window(app, &root.join("usr/bin/bicraft-cli"), &dir)
            .map_err(|e| format!("{e}\n(the AppImage's {program} under Xvfb)"))?;
    }
    Ok(())
}

/// An X server without a screen, stopped when dropped.
pub(crate) struct Xvfb {
    child: std::process::Child,
    /// Its `DISPLAY`.
    pub(crate) display: String,
}

impl Xvfb {
    /// `None` when there is no `Xvfb` on `PATH`.
    pub(crate) fn start() -> Result<Option<Xvfb>, String> {
        let spawned = Command::new("Xvfb")
            .args([
                "-displayfd",
                "1",
                "-screen",
                "0",
                "1400x900x24",
                "-nolisten",
                "tcp",
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn();
        let child = match spawned {
            Ok(c) => c,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(format!("smoke: Xvfb: {e}")),
        };
        let mut server = Xvfb {
            child,
            display: String::new(),
        };
        // it writes its display's number once it is ready, or ends
        let mut number = String::new();
        if let Some(out) = server.child.stdout.take() {
            let _ = BufReader::new(out).read_line(&mut number);
        }
        if number.trim().is_empty() {
            return Err("smoke: Xvfb did not start".into());
        }
        server.display = format!(":{}", number.trim());
        Ok(Some(server))
    }
}

impl Drop for Xvfb {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Set to `1` where a window can be shown (the macOS release jobs): the smoke test then starts
/// the desktop app in a real window (docs/dev/checks.md "The desktop app in a real window").
const WINDOW_VAR: &str = "BICRAFT_SMOKE_WINDOW";
/// How long the app may take to write its control file.
const WINDOW_START: Duration = Duration::from_secs(60);
/// How long one control request may take (the client waits 75 s for a reply, `ui.wait` 55 s).
const WINDOW_REQUEST: Duration = Duration::from_secs(120);

/// The desktop app `app` in a real window (`--control 0`), its files in `dir`: the synthetic Retail template saved as a
/// project, then through `bicraft-cli ui`: inspect, open it, wait, a screenshot, the Model and
/// Report views, inspect again. Every request must be answered in time and the app must still
/// run at the end; it is then stopped, and must end from that stop, not from a signal of its
/// own. Its stderr stays in `bicraft-stderr.txt` of `dir` on failure.
fn window(mut app: Command, cli: &Path, dir: &Path) -> Result<(), String> {
    std::fs::create_dir_all(dir).map_err(|e| format!("smoke: {}: {e}", dir.display()))?;
    let retail = dir.join("Retail.pbip");
    stdout_of(
        Command::new(cli)
            .arg("run")
            .arg("--cmd")
            .arg(format!(
                "template.new={}",
                serde_json::json!({"id": "retail", "lang": "en"})
            ))
            .arg("--cmd")
            .arg(format!("file.save_as={}", serde_json::json!({"path": retail}))),
        "the Retail template saved as a project",
    )?;
    let control = dir.join("control.json");
    let log = dir.join("bicraft-stderr.txt");
    let stderr = std::fs::File::create(&log).map_err(|e| format!("smoke: {}: {e}", log.display()))?;
    let mut child = app
        .arg("--control")
        .arg("0")
        .arg("--control-file")
        .arg(&control)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(stderr)
        .spawn()
        .map_err(|e| format!("smoke: window: {e}"))?;
    let driven = drive(&mut child, cli, &control, &retail, dir);
    // our stop: on Unix SIGKILL, which an app that aborted on its own (SIGABRT) never reports
    let state = child.try_wait();
    let _ = child.kill();
    let status = child.wait();
    let fail = |what: String| format!("{what}\n(the app's stderr: {})", log.display());
    match (driven, state) {
        (Err(e), _) => return Err(fail(explain(e, &log))),
        (Ok(()), Ok(Some(s))) => {
            return Err(fail(format!("smoke: window: the app ended on its own ({s})")));
        }
        (Ok(()), Err(e)) => return Err(fail(format!("smoke: window: {e}"))),
        (Ok(()), Ok(None)) => {}
    }
    let status = status.map_err(|e| fail(format!("smoke: window: {e}")))?;
    if !ended_by_our_stop(status) {
        return Err(fail(format!(
            "smoke: window: the app did not end from our stop ({status})"
        )));
    }
    eprintln!("smoke: window ok (opened, drawn, Model and Report views, still running when stopped)");
    Ok(())
}

/// The requests of [`window`], each bounded in time, the app checked alive before each one.
fn drive(
    child: &mut std::process::Child,
    cli: &Path,
    control: &Path,
    retail: &Path,
    dir: &Path,
) -> Result<(), String> {
    // the control file comes before the window opens (created, then its token written);
    // requests wait for the first frame
    let written = || {
        std::fs::read(control)
            .ok()
            .and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok())
            .is_some_and(|v| v.get("addr").is_some() && v.get("token").is_some())
    };
    let start = std::time::Instant::now();
    while !written() {
        alive(child)?;
        if start.elapsed() > WINDOW_START {
            return Err(format!(
                "smoke: window: no control file after {} s",
                WINDOW_START.as_secs()
            ));
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    let shot = dir.join("window.png");
    let path = serde_json::json!({"path": retail}).to_string();
    let steps: [(&str, Option<&str>, Option<&Path>); 7] = [
        ("ui.inspect", None, None),
        ("app.open", Some(&path), None),
        ("ui.wait", None, None),
        ("ui.screenshot", None, Some(&shot)),
        ("ui.set", Some(r#"{"view": "model"}"#), None),
        ("ui.set", Some(r#"{"view": "report"}"#), None),
        ("ui.inspect", None, None),
    ];
    for (i, (method, params, out)) in steps.into_iter().enumerate() {
        alive(child)?;
        let mut c = Command::new(cli);
        c.arg("ui").arg("--control").arg(control).arg(method);
        if let Some(p) = params {
            c.arg(p);
        }
        if let Some(o) = out {
            c.arg("--out").arg(o);
        }
        bounded(c, &dir.join(format!("request-{}", i + 1)), method)
            .map_err(|e| alive(child).err().unwrap_or(e))?;
    }
    let png = std::fs::read(&shot).unwrap_or_default();
    if !png.starts_with(b"\x89PNG\r\n\x1a\n") {
        return Err(format!(
            "smoke: window: ui.screenshot wrote no PNG ({})",
            shot.display()
        ));
    }
    eprintln!("smoke: window screenshot {} bytes", png.len());
    alive(child)
}

/// Err when the app has ended.
fn alive(child: &mut std::process::Child) -> Result<(), String> {
    match child.try_wait() {
        Ok(None) => Ok(()),
        Ok(Some(s)) => Err(format!("smoke: window: the app ended on its own ({s})")),
        Err(e) => Err(format!("smoke: window: {e}")),
    }
}

/// Runs `c` with its output in `<base>.out` and `<base>.err`, killed past [`WINDOW_REQUEST`].
fn bounded(mut c: Command, base: &Path, what: &str) -> Result<(), String> {
    let file = |ext: &str| {
        let p = base.with_extension(ext);
        std::fs::File::create(&p)
            .map(|f| (p.clone(), f))
            .map_err(|e| format!("smoke: {}: {e}", p.display()))
    };
    let (out, out_file) = file("out")?;
    let (err, err_file) = file("err")?;
    let mut child = c
        .stdin(Stdio::null())
        .stdout(out_file)
        .stderr(err_file)
        .spawn()
        .map_err(|e| format!("smoke: {what}: {e}"))?;
    let start = std::time::Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(s)) => break s,
            Ok(None) if start.elapsed() > WINDOW_REQUEST => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!(
                    "smoke: window: {what} not answered within {} s",
                    WINDOW_REQUEST.as_secs()
                ));
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(100)),
            Err(e) => return Err(format!("smoke: {what}: {e}")),
        }
    };
    if status.success() {
        return Ok(());
    }
    let text = |p: &Path| std::fs::read_to_string(p).unwrap_or_default();
    Err(format!(
        "smoke: window: {what} failed ({status}): {}{}",
        text(&out).trim(),
        text(&err).trim()
    ))
}

/// A failure of the window check, said as a runner without a GPU surface when the app's stderr
/// shows wgpu's error (eframe's `WGPU error: …`): not a BIcraft bug.
fn explain(e: String, log: &Path) -> String {
    let stderr = std::fs::read_to_string(log).unwrap_or_default();
    if stderr.contains("WGPU error") {
        format!(
            "smoke: window: no GPU surface on this runner ({}); {e}",
            stderr.trim()
        )
    } else {
        e
    }
}

/// Unix: the app ended from our SIGKILL. Elsewhere `kill` gives no signal to check.
fn ended_by_our_stop(status: std::process::ExitStatus) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::process::ExitStatusExt;
        status.signal() == Some(9)
    }
    #[cfg(not(unix))]
    {
        !status.success()
    }
}

fn tar_program() -> PathBuf {
    if cfg!(windows) {
        // System32's bsdtar extracts zip; a Git-for-Windows GNU tar earlier on PATH would not.
        let root = std::env::var_os("SystemRoot").unwrap_or_else(|| "C:\\Windows".into());
        PathBuf::from(root).join("System32").join("tar.exe")
    } else {
        PathBuf::from("tar")
    }
}

fn expect_ok(mut c: Command, what: &str) -> Result<(), String> {
    let o = c.output().map_err(|e| format!("smoke: {what}: {e}"))?;
    if o.status.success() {
        Ok(())
    } else {
        Err(format!(
            "smoke: {what} failed ({}): {}",
            o.status,
            String::from_utf8_lossy(&o.stderr)
        ))
    }
}

fn stdout_of(c: &mut Command, what: &str) -> Result<String, String> {
    let o = c.output().map_err(|e| format!("smoke: {what}: {e}"))?;
    if !o.status.success() {
        return Err(format!(
            "smoke: {what} failed ({}): {}{}",
            o.status,
            String::from_utf8_lossy(&o.stdout),
            String::from_utf8_lossy(&o.stderr)
        ));
    }
    Ok(String::from_utf8_lossy(&o.stdout).trim().to_owned())
}

/// `initialize` then `tools/list`; the server must exit when stdin closes.
fn mcp(bin: &Path, version: &str) -> Result<(), String> {
    let mut child = Command::new(bin)
        .arg("mcp")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("smoke: mcp: {e}"))?;
    let result = mcp_session(&mut child, version);
    if result.is_err() {
        let _ = child.kill();
    }
    let status = child.wait().map_err(|e| format!("smoke: mcp: {e}"))?;
    result?;
    if !status.success() {
        return Err(format!("smoke: mcp exited with {status}"));
    }
    eprintln!("smoke: mcp handshake ok");
    Ok(())
}

fn mcp_session(child: &mut std::process::Child, version: &str) -> Result<(), String> {
    let mut stdin = child.stdin.take().ok_or("smoke: mcp: no stdin")?;
    let stdout = child.stdout.take().ok_or("smoke: mcp: no stdout")?;
    // Lines are read on a thread so a hung server fails the check instead of blocking it.
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        for line in BufReader::new(stdout).lines() {
            if tx.send(line).is_err() {
                break;
            }
        }
    });
    let send = |stdin: &mut std::process::ChildStdin, msg: serde_json::Value| {
        writeln!(stdin, "{msg}")
            .and_then(|()| stdin.flush())
            .map_err(|e| format!("smoke: mcp write: {e}"))
    };
    let ask =
        |stdin: &mut std::process::ChildStdin, req: serde_json::Value| -> Result<serde_json::Value, String> {
            send(stdin, req)?;
            let line = rx
                .recv_timeout(MCP_TIMEOUT)
                .map_err(|_| "smoke: mcp: no answer".to_owned())?
                .map_err(|e| format!("smoke: mcp read: {e}"))?;
            serde_json::from_str(&line).map_err(|e| format!("smoke: mcp: bad JSON `{line}`: {e}"))
        };
    let init = ask(
        &mut stdin,
        serde_json::json!({"jsonrpc": "2.0", "id": 1, "method": "initialize",
        "params": {"protocolVersion": "2025-06-18", "capabilities": {},
                   "clientInfo": {"name": "xtask-dist", "version": "1"}}}),
    )?;
    let info = init.pointer("/result/serverInfo");
    if info
        .and_then(|i| i.get("name"))
        .and_then(serde_json::Value::as_str)
        != Some("bicraft")
        || info
            .and_then(|i| i.get("version"))
            .and_then(serde_json::Value::as_str)
            != Some(version)
    {
        return Err(format!("smoke: mcp initialize answered {init}"));
    }
    send(
        &mut stdin,
        serde_json::json!({"jsonrpc": "2.0", "method": "notifications/initialized"}),
    )?;
    let tools = ask(
        &mut stdin,
        serde_json::json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list"}),
    )?;
    let n = tools
        .pointer("/result/tools")
        .and_then(serde_json::Value::as_array)
        .map_or(0, Vec::len);
    if n == 0 {
        return Err(format!("smoke: mcp tools/list answered {tools}"));
    }
    eprintln!("smoke: mcp lists {n} tools");
    // Closing stdin ends the server.
    drop(stdin);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_library_the_loader_did_not_take_from_the_image_is_named() {
        let line = |dir: &str, soname: &str| format!("     12:\tcalling init: {dir}/{soname}\n");
        let image = "/tmp/x/usr/lib/bicraft/bin/../window-libs";
        let all: String = libs::LIBRARIES.iter().map(|l| line(image, l.soname)).collect();
        assert!(not_loaded(&all).is_empty());
        // absent, or the system's copy
        let soname = "libxkbcommon-x11.so.0";
        let without = all.replace(&line(image, soname), "");
        assert_eq!(not_loaded(&without), [soname]);
        let system = without + &line("/usr/lib/x86_64-linux-gnu", soname);
        assert_eq!(not_loaded(&system), [soname]);
    }
}
