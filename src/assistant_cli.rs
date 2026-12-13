//! The AI Assistant through an AI app the person has installed and signed in to with their own
//! subscription: Claude Code (a Claude plan), Codex (a ChatGPT plan) or Antigravity (a Google
//! account). AniCraft never sees the sign-in: the app keeps it, as it does in a code editor.
//!
//! Each message runs the app once, without a window, in an empty folder of its own, with the
//! message on its standard input: what it may do, AniCraft's commands, the document as it is and
//! the conversation so far. The app answers in words and, to change the document, one block of
//! steps (`anicraft-steps`, a JSON list of `{command, params}`); AniCraft runs those steps itself,
//! through the same tools as the other services, so every edit is an undo step and stays inside
//! the automation roots. The app is given no tool of AniCraft's and runs with its own safety
//! settings on (Codex read-only, the others without permission to change anything), so it can't
//! touch the computer either.
//!
//! Where the apps come from, so nothing needs installing by hand:
//! * `ai-runtime/` beside `anicraft.exe`, which the installer carries (made by
//!   `scripts/fetch-ai-runtime.ps1`): `node/` (Node.js and npm) and `apps/` (Codex and Gemini CLI,
//!   installed there). It works with no Node.js on the computer and no internet to install.
//! * The settings folder's `AI apps`, where AniCraft installs and updates apps itself with that
//!   npm (or the computer's): Claude Code, which may not be passed on in an installer, and newer
//!   versions of the others. It is searched first, so an update wins over the bundled copy.
//! * Then the computer's own PATH.

use crate::assistant_net::{Call, Picture, Reply, Turn, Usage};
use serde_json::{Value, json};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

/// Longest one answer may take.
const TIMEOUT: Duration = Duration::from_secs(1200);
/// Rounds for one message: the first, then more to fix steps that failed or, for a drawing, to
/// look at the frame and correct it ([`LOOKS`]).
pub const MAX_ROUNDS: usize = 7;
/// How many times an app is shown the frame after a drawing's steps ran, to check and correct it
/// (or to go on, such as posing the parts it built).
pub const LOOKS: usize = 4;
/// Most of the conversation sent back each time, in turns.
const KEEP_TURNS: usize = 40;
/// How much of an app's error output is shown.
const ERROR_CHARS: usize = 600;
/// The fence around the steps in an answer.
const FENCE: &str = "```anicraft-steps";

/// What the window needs to know about one app.
pub struct AppInfo {
    /// Its npm package, for installing and updating it.
    pub package: &'static str,
    /// How to install it (shown with a Copy button).
    pub install: &'static str,
    /// What to run, after the program, to sign in.
    pub sign_in: &'static [&'static str],
    /// The models offered; "default" is the app's own choice.
    pub models: &'static [&'static str],
}

pub fn info(provider: &str) -> AppInfo {
    match provider {
        // i18n-exempt: a command line
        "claude-code" => AppInfo { package: "@anthropic-ai/claude-code", install: "npm install -g @anthropic-ai/claude-code", sign_in: &[], models: &["default", "sonnet", "opus", "haiku"] },
        // i18n-exempt: a command line
        "codex" => AppInfo { package: "@openai/codex", install: "npm install -g @openai/codex", sign_in: &["login"], models: &["default"] },
        // Antigravity installs from Google's own installer (no npm package); its models are
        // listed by `agy models`.
        // i18n-exempt: a web address
        _ => AppInfo { package: "", install: "https://antigravity.google", sign_in: &[], models: &["default"] },
    }
}

/// The runtime the installer carries: `ai-runtime` beside the program (or `ANICRAFT_AI_RUNTIME`).
pub fn bundled_dir() -> Option<PathBuf> {
    // i18n-exempt: a folder's and a variable's names
    let dir = std::env::var_os("ANICRAFT_AI_RUNTIME").map(PathBuf::from).or_else(|| std::env::current_exe().ok()?.parent().map(|d| d.join("ai-runtime")))?;
    dir.is_dir().then_some(dir)
}

/// Where AniCraft installs and updates apps itself: the settings folder's `AI apps`.
pub fn user_apps_dir() -> Option<PathBuf> {
    // i18n-exempt: a folder's name on disk
    crate::platform::config_dir().map(|d| d.join("AI apps"))
}

/// The bundled Node.js folder, when the runtime has one.
fn node_dir() -> Option<PathBuf> {
    let d = bundled_dir()?.join("node");
    let node = if cfg!(windows) { d.join("node.exe") } else { d.join("bin").join("node") };
    node.is_file().then_some(d)
}

/// Folders an npm prefix keeps its programs in.
fn prefix_bins(prefix: PathBuf) -> [PathBuf; 2] {
    [prefix.join("bin"), prefix]
}

/// The PATH apps run with: the bundled Node.js first, so the apps' launchers find it.
fn run_path() -> Option<std::ffi::OsString> {
    let mut dirs: Vec<PathBuf> = Vec::new();
    if let Some(n) = node_dir() {
        dirs.push(n.join("bin"));
        dirs.push(n);
    }
    dirs.extend(std::env::var_os("PATH").map(|p| std::env::split_paths(&p).collect::<Vec<_>>()).unwrap_or_default());
    std::env::join_paths(dirs).ok()
}

/// A command for an app or for npm, run with the bundled Node.js on its PATH and no window.
fn command(program: &Path) -> Command {
    let mut cmd = Command::new(program);
    if let Some(path) = run_path() {
        // i18n-exempt: a variable's name
        cmd.env("PATH", path);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // No console window over AniCraft.
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd
}

/// npm: the bundled one, else the computer's.
pub fn npm() -> Option<PathBuf> {
    let bundled = node_dir().map(|d| if cfg!(windows) { d.join("npm.cmd") } else { d.join("bin").join("npm") }).filter(|p| p.is_file());
    bundled.or_else(|| find_on(&system_dirs(), "npm"))
}

/// The computer's PATH, and where installers put programs (for a PATH this run started with
/// before they were installed).
fn system_dirs() -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = std::env::var_os("PATH").map(|p| std::env::split_paths(&p).collect()).unwrap_or_default();
    // i18n-exempt: variables' and folders' names
    for (var, sub) in [("APPDATA", "npm"), ("USERPROFILE", ".local/bin"), ("HOME", ".local/bin"), ("HOME", ".npm-global/bin"), ("USERPROFILE", ".gemini/bin"), ("HOME", ".gemini/bin")] {
        if let Some(v) = std::env::var_os(var) {
            dirs.push(PathBuf::from(v).join(sub));
        }
    }
    dirs
}

fn find_on(dirs: &[PathBuf], program: &str) -> Option<PathBuf> {
    let names: Vec<String> = if cfg!(windows) { ["exe", "cmd", "bat"].iter().map(|e| format!("{program}.{e}")).collect() } else { vec![program.to_string()] };
    dirs.iter().flat_map(|d| names.iter().map(move |n| d.join(n))).find(|f| f.is_file())
}

/// Where an app is found, in the person's words.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    /// Installed or updated by AniCraft, in the settings folder.
    AniCraft,
    /// Carried by AniCraft's installer.
    Bundled,
    /// Installed on the computer.
    System,
}

/// Where the app is: AniCraft's own copy first, then the bundled one, then the computer's.
pub fn locate(program: &str) -> Option<(PathBuf, Source)> {
    if let Some(p) = user_apps_dir().and_then(|d| find_on(&prefix_bins(d), program)) {
        return Some((p, Source::AniCraft));
    }
    if let Some(p) = bundled_dir().and_then(|d| find_on(&prefix_bins(d.join("apps")), program)) {
        return Some((p, Source::Bundled));
    }
    find_on(&system_dirs(), program).map(|p| (p, Source::System))
}

/// Where the app is (see [`locate`]).
pub fn find(program: &str) -> Option<PathBuf> {
    locate(program).map(|(p, _)| p)
}

/// The first `x.y.z` in a line of text.
fn version_in(text: &str) -> Option<String> {
    text.split(|c: char| !(c.is_ascii_digit() || c == '.')).find(|t| t.split('.').filter(|p| !p.is_empty()).count() >= 3).map(|t| t.trim_matches('.').to_string())
}

/// Whether version `a` is older than `b` (numeric parts compared in order).
pub fn older(a: &str, b: &str) -> bool {
    let parts = |v: &str| v.split('.').map(|p| p.parse::<u64>().unwrap_or(0)).collect::<Vec<_>>();
    parts(a) < parts(b)
}

/// The installed app's version (`--version`), when it says one.
pub fn installed_version(program: &Path) -> Option<String> {
    // Tests click every control: they never start a program, open a terminal or go online.
    if cfg!(test) {
        return None;
    }
    let out = command(program).arg("--version").stdin(Stdio::null()).output().ok()?;
    version_in(&String::from_utf8_lossy(&out.stdout)).or_else(|| version_in(&String::from_utf8_lossy(&out.stderr)))
}

/// The newest version npm has of a package.
pub fn latest_version(package: &str) -> Result<String, String> {
    // An app that isn't on npm (Antigravity) updates itself.
    if package.is_empty() {
        return Err(String::new());
    }
    // Tests click every control: they never start a program, open a terminal or go online.
    if cfg!(test) {
        return Err(String::new());
    }
    let url = format!("https://registry.npmjs.org/{}/latest", package.replace('/', "%2F"));
    let agent: ureq::Agent = ureq::Agent::config_builder().timeout_global(Some(Duration::from_secs(20))).build().into();
    let mut resp = agent.get(url).call().map_err(|e| e.to_string())?;
    let body = resp.body_mut().read_to_string().map_err(|e| e.to_string())?;
    let v: Value = serde_json::from_str(&body).map_err(|e| e.to_string())?;
    v.get("version").and_then(Value::as_str).map(str::to_string).ok_or_else(|| tr!("npm gave no version").into())
}

/// Installs (or updates to) the newest version of an app into AniCraft's own apps folder, with
/// the bundled npm or the computer's. Needs the internet.
pub fn install(provider: &str) -> Result<(), String> {
    if provider == "antigravity" {
        return update_antigravity();
    }
    // Tests click every control: they never start a program, open a terminal or go online.
    if cfg!(test) {
        return Ok(());
    }
    let npm = npm().ok_or_else(|| tr!("There is no npm to install with: AniCraft's own runtime isn't here and Node.js isn't installed.").to_string())?;
    let prefix = user_apps_dir().ok_or_else(|| tr!("there is no settings folder").to_string())?;
    std::fs::create_dir_all(&prefix).map_err(|e| e.to_string())?;
    let package = format!("{}@latest", info(provider).package);
    // i18n-exempt: npm's flags
    let out = command(&npm).args(["install", "-g", "--no-fund", "--no-audit", "--prefix"]).arg(&prefix).arg(&package).stdin(Stdio::null()).output().map_err(|e| e.to_string())?;
    if out.status.success() {
        return Ok(());
    }
    let said = String::from_utf8_lossy(&out.stderr);
    let tail: String = said.trim().chars().rev().take(ERROR_CHARS).collect::<Vec<_>>().into_iter().rev().collect();
    Err(tr!("npm couldn't install {package} (are you online?): {reason}", package = package, reason = tail))
}

/// Whether the app has a sign-in it can use, and how it signs in, in the person's words.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SignIn {
    /// Signed in: with what.
    Yes(String),
    /// Not yet.
    No,
}

/// Where the person's home folder is.
fn home() -> Option<PathBuf> {
    // i18n-exempt: variables' names
    std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME")).map(PathBuf::from)
}

/// Whether the app is signed in: the sign-in each app keeps for itself (shared with its own
/// desktop app or editor extension when the person has one), or, for Gemini CLI, a Gemini API key.
pub fn signed_in(provider: &str) -> SignIn {
    let has = |rel: &str| home().is_some_and(|h| h.join(rel).is_file());
    // i18n-exempt: files' and variables' names
    match provider {
        "claude-code" if has(".claude/.credentials.json") || std::env::var_os("ANTHROPIC_API_KEY").is_some() => SignIn::Yes(tr!("your Claude account").into()),
        // On macOS the sign-in is in the Keychain, where it can't be seen from here: it is checked by the first answer.
        "claude-code" if cfg!(target_os = "macos") => SignIn::Yes(tr!("your Claude account").into()),
        "codex" if std::env::var_os("CODEX_HOME").map(PathBuf::from).or_else(|| home().map(|h| h.join(".codex"))).is_some_and(|d| d.join("auth.json").is_file()) => SignIn::Yes(tr!("your ChatGPT account").into()),
        "antigravity" if has(".gemini/oauth_creds.json") => SignIn::Yes(tr!("your Google account").into()),
        _ => SignIn::No,
    }
}

/// Antigravity: installed from Google's own installer, so AniCraft can only ask it to update itself.
fn update_antigravity() -> Result<(), String> {
    if cfg!(test) {
        return Ok(());
    }
    let program = find("agy").ok_or_else(|| tr!("Antigravity isn't installed: get it from antigravity.google, then sign in.").to_string())?;
    let out = command(&program).arg("update").stdin(Stdio::null()).output().map_err(|e| e.to_string())?;
    if out.status.success() { Ok(()) } else { Err(String::from_utf8_lossy(&out.stderr).trim().chars().take(ERROR_CHARS).collect()) }
}

/// The models an app offers, when it can list them (Antigravity: `agy models`); "default" first.
pub fn app_models(provider: &str) -> Result<Vec<String>, String> {
    let mut list = vec!["default".to_string()];
    if provider != "antigravity" || cfg!(test) {
        list.extend(info(provider).models.iter().filter(|m| **m != "default").map(|m| m.to_string()));
        return Ok(list);
    }
    let program = find("agy").ok_or_else(|| tr!("Antigravity isn't installed").to_string())?;
    let out = command(&program).arg("models").stdin(Stdio::null()).output().map_err(|e| e.to_string())?;
    // One model a line: its id, a tab, its name.
    list.extend(String::from_utf8_lossy(&out.stdout).lines().filter_map(|l| l.split('\t').next()).map(str::trim).filter(|id| !id.is_empty() && !id.contains(' ')).map(str::to_string));
    Ok(list)
}

/// Opens a terminal running the app's sign-in, where the person signs in with their own plan.
pub fn sign_in(program: &Path, provider: &str) -> Result<(), String> {
    // Tests click every control: they never start a program, open a terminal or go online.
    if cfg!(test) {
        return Ok(());
    }
    #[cfg(windows)]
    {
        let mut cmd = Command::new("cmd");
        if let Some(path) = run_path() {
            // i18n-exempt: a variable's name
            cmd.env("PATH", path);
        }
        cmd
            // i18n-exempt: a command line
            .args(["/c", "start", "AniCraft sign-in", "cmd", "/k"])
            .arg(program)
            .args(info(provider).sign_in)
            .spawn()
            .map(|_| ())
            .map_err(|e| e.to_string())
    }
    #[cfg(not(windows))]
    {
        let line = std::iter::once(program.display().to_string()).chain(info(provider).sign_in.iter().map(|s| s.to_string())).collect::<Vec<_>>().join(" ");
        Err(tr!("Open a terminal and run: {command}", command = line))
    }
}

// i18n-exempt: read by the model, not shown
const INSTRUCTIONS: &str = "You are the AI assistant inside AniCraft, a 2D animation studio, \
answering the person in its chat panel. Open and look at every picture file listed below (the \
person's pictures and the current frame): you need to see them. Apart from that you can't run \
tools, commands or programs here, and must not try: AniCraft runs the steps you write. To change the document, end your reply with exactly \
one fenced block like this:\n\n```anicraft-steps\n[{\"command\": \"draw.rect\", \"params\": \
{\"x\": 10, \"y\": 10, \"w\": 50, \"h\": 40, \"fill\": \"#ff0000\"}}]\n```\n\nUse only command \
ids from the list below, with params as their summaries describe. Frames are 0-based. Steps run \
in order on the current scene, layer, frame and selection described below; each edit can be \
undone. If a step fails you will be told why and can send corrected steps. Commands that would \
lose work or replace a file need \"confirm\": true: ask the person first. Before the block, say in \
a sentence or two what you are doing. If no change is needed, answer without a block. Keep \
answers short.";

/// How to draw and animate well: sent to the apps, and to the API services with their tools.
// i18n-exempt: read by the model, not shown
pub const DRAWING: &str = "Drawing well:
- Plan first: the stage size is in the document below; place things with real coordinates on it. \
Draw with draw.path (SVG path data with curves: C and Q) for organic shapes such as heads, hair, \
hands and clothes, not only ellipses and rectangles. Give fills and a darker outline \
(stroke, stroke_width 2-3).
- A reference picture to bring to life (a person, animal, plant or other illustrated subject): \
never redraw it by hand: that changes faces, clothes and proportions. Two ways, both from the \
prepared transparent PNG (the file.import path below):
  A. Trace and cut (the default: a vector puppet that looks like the picture, with parts that turn \
at their joints), in rounds; you are shown the frame and sent the layers' ids after each:
  1. layer.new {name: \"Source artwork\"}, file.import {path (the exact file.import path below), \
x: 0, y: 0, layer: \"active\"}, edit.select_all, modify.trace_bitmap {color_threshold: 40, \
min_area: 16, curve_fit: \"tight\"}. The picture's own pixels are now stage coordinates (it may run past the stage: leave \
it so; don't move, scale or fit anything before the parts are cut: the cut boxes are read off the \
picture's own pixels; fitting is step 3).
  2. Cut the parts that move from that layer, reading each box off the picture: layer.select \
{layer: its id}, edit.deselect, raw.select_rect {x0, y0, x1, y1}, edit.cut, layer.new {name}, \
edit.paste_in_place, modify.convert_to_symbol {name}, modify.transformation_point {x, y} (its \
joint), layer.set_properties {locked: true} (always: the next box cuts into an unlocked part too). \
For a standing figure: each arm below the sleeve, its box starting past the body's edge in the \
background between them; each leg from just below the shirt's hem down with its shoe and its half \
of the shorts or skirt; the head from the neck up; boxes never overlap each other. For an animal: \
legs, tail and head; for a vehicle: wheels and doors. Rear parts go below the body, front parts \
above it. On the body's layer draw.ellipse {x, y, w, h, fill: the colour there, stroke: null}: a \
joint cover under each joint with no outline (an outline shows as a ring), so no gap opens when a \
part turns.
  3. Unlock the part layers, make what is left a symbol (layer.select {layer, select: true}, \
modify.convert_to_symbol), fit everything on the stage (edit.select_all, modify.transform {a: s, \
b: 0, c: 0, d: s, e, f}: about 85% of the stage height, centred), edit.deselect. Test each joint: \
turn every limb about 20 degrees in one block of steps; you are shown the frame; if anything else \
moved with a limb or a part came apart, edit.undo back and cut it again; then turn them back. Then \
pose it as below. A figure drawn from the front walks on the spot: legs swing about +-12 degrees, \
so they don't cross, and the body bobs 6-10 px.
  B. Warp mesh, only when the person asks to keep the picture's exact pixels or for soft bending: \
layer.new {name: \"Character artwork\"}, file.import {path, x: 0, y: 0, layer: \"active\"}, \
edit.select_all, fit it with modify.transform from the picture's pixel size and the stage size, \
warp.add {resolution: 24}, warp.info. Next round, from the bounds warp.info returned: stable pins \
first (head or chest, pelvis), then joint pins (shoulders, elbows, wrists, hips, knees, ankles) on \
visible artwork, warp.info again; then animate with warp.pin_move on pose keyframes, small motions, \
never stretching the face, hair or clothing.
- An articulated subject (character, person, animal, bird): NEVER draw everything on one layer. \
Every animatable part MUST be drawn on its own separate named layer with layer.new, converted to a \
graphic symbol (modify.convert_to_symbol {name}), and given a transformation point at its pivot joint \
(modify.transformation_point {x, y}):\n  \
* For a human/cartoon character (ordered from back to front):\n    \
- Far limbs (behind body): 'Far upper arm', 'Far forearm', 'Far hand', 'Far thigh', 'Far shin', 'Far foot/shoe'.\n    \
- Torso/Body: 'Body'.\n    \
- Near leg: 'Near thigh', 'Near shin', 'Near foot/shoe'.\n    \
- Head & facial features (each on its own separate layer for expressions & lip sync): 'Head base', 'Mouth', 'Nose', 'Eyes', 'Eyebrows', 'Hair'.\n    \
- Near arm: 'Near upper arm', 'Near forearm' (mid-hand), 'Near hand' (palm with fingers).\n  \
* For an animal or bird:\n    \
- 'Tail', 'Far legs/wing', 'Torso/Body', 'Near legs/wing', 'Neck', 'Head', 'Snout/Beak', 'Eyes', 'Ears/Crest'.\n  \
* Joints: Always set modify.transformation_point {x, y} on each part's joint (shoulder, elbow, wrist, hip, knee, ankle, neck, jaw) so it rotates cleanly without dislocating.
- Then pose it, in a later round (you'll be sent the layers' ids): timeline.insert_frame \
{all_layers: true, frame: last}; for each part and pose keyframe: timeline.insert_keyframe \
{layer, frame}, timeline.goto {frame}, layer.select {layer, select: true}, element.set_transform \
{rotation} (and x, y for the body's bob); then timeline.create_tween {layer, frame} on each \
keyframe but the last.
- A walk cycle (24 frames at 24 fps): keys at 0, 6, 12, 18 and 24 (24 the same as 0, so it \
loops). 0 contact: front leg forward heel down, back leg behind, arms opposite to the legs. 3 down: \
body lowest, knees bent. 6 passing: legs together under the body; 9 up: body highest. 12 is the \
contact on the other side (legs and arms swapped); 18 passing again. Thighs swing about \
+-25 degrees, shins bend 0-40 degrees behind, arms swing about +-20 degrees, the body bobs 6-10 px.
- Keep the request whole: build the complete subject before animating, and animate every part, \
not one shape sliding along a path.";

/// Namespaces an app never needs to draw or animate: files, publishing, the person's
/// preferences, plug-ins, saved commands, the desktop, the window's views and helpers.
const LEFT_OUT: [&str; 13] = ["file", "publish", "prefs", "plugin", "macro", "recent", "desktop", "recovery", "template", "control", "find", "explorer", "raw"];
/// Longest command summary sent: the first part says what it takes.
const SUMMARY_CHARS: usize = 220;

/// AniCraft's commands an app may use, one per line: `id: params`, each summary cut short. The
/// whole list (with files, preferences and long explanations) is about 145,000 characters,
/// which every answer would read first; this one is a fraction of it, and answers come faster.
fn catalog() -> &'static str {
    static C: OnceLock<String> = OnceLock::new();
    C.get_or_init(|| {
        anicraft_engine::commands()
            .iter()
            // file.import and raw.select_rect stay: a reference picture goes on the stage to draw over and cut parts.
            .filter(|c| c.id != "view.assistant" && (c.id == "file.import" || c.id == "raw.select_rect" || !LEFT_OUT.contains(&c.id.split('.').next().unwrap_or(""))))
            .filter(|c| !c.id.starts_with("view.") || c.mutates)
            .map(|c| {
                let summary: String = c.params.chars().take(SUMMARY_CHARS).collect();
                let more = if c.params.chars().count() > SUMMARY_CHARS { "…" } else { "" };
                format!("{}: {summary}{more}", c.id)
            })
            .collect::<Vec<_>>()
            .join("\n")
    })
}

/// What a run of steps answered, cut to a size the app can read in full: a read-only step
/// (frames.artwork, element bounds) is asked for its answer.
fn answers(text: &str) -> String {
    const MAX: usize = 4_000;
    let flat: String = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if flat.chars().count() > MAX { format!("{}…", flat.chars().take(MAX).collect::<String>()) } else { flat }
}

/// The conversation as the app reads it.
fn transcript(turns: &[Turn]) -> String {
    let short = |s: &str| if s.chars().count() > 400 { format!("{}…", s.chars().take(400).collect::<String>()) } else { s.to_string() };
    let from = turns.len().saturating_sub(KEEP_TURNS);
    let mut out = Vec::new();
    for t in &turns[from..] {
        // i18n-exempt: read by the model, not shown
        match t {
            // i18n-exempt: read by the model, not shown
            Turn::User { text, .. } => out.push(format!("Person: {text}")),
            Turn::Assistant { text, calls, .. } => {
                let steps: Vec<String> = calls.iter().flat_map(|c| c.args.get("steps").and_then(Value::as_array).cloned().unwrap_or_default()).filter_map(|s| s.get("command").and_then(Value::as_str).map(str::to_string)).collect();
                // i18n-exempt: read by the model, not shown
                let ran = if steps.is_empty() { String::new() } else { format!(" [steps sent: {}]", steps.join(", ")) };
                // i18n-exempt: read by the model, not shown
                out.push(format!("You: {}{ran}", text.trim()));
            }
            Turn::Results(outs) => {
                for o in outs {
                    // i18n-exempt: read by the model, not shown
                    out.push(if o.is_error { format!("AniCraft: the steps failed: {}", short(&o.text)) } else { format!("AniCraft: the steps ran and answered: {}", answers(&o.text)) });
                }
            }
            Turn::Note(_) => {}
        }
    }
    out.join("\n")
}

/// Everything the app is sent for one answer; `images` are pictures the person attached to the
/// last message, saved where the app can look at them; `imports` are the same pictures where
/// file.import can read them; `look` is the frame as it is now, after the app's steps ran.
pub fn prompt(state: &str, turns: &[Turn], images: &[PathBuf], imports: &[PathBuf], look: Option<&Path>) -> String {
    let mut pictures = String::new();
    if !images.is_empty() {
        // i18n-exempt: read by the model, not shown
        pictures.push_str(&format!("\n\n## Pictures the person attached (look at them)\n{}", images.iter().map(|p| format!("- {}", p.display())).collect::<Vec<_>>().join("\n")));
    }
    if !imports.is_empty() {
        // i18n-exempt: read by the model, not shown
        let files = imports
            .iter()
            .map(|path| {
                let size = std::fs::read(path)
                    .ok()
                    .and_then(|bytes| anicraft_doc::decode_png(&bytes))
                    // i18n-exempt: read by the model or a command-line flag, not shown
                    .map(|pixels| format!("; pixels: {}x{}", pixels.width, pixels.height))
                    .unwrap_or_default();
                let quoted = serde_json::to_string(&path.display().to_string()).unwrap_or_default();
                // i18n-exempt: read by the model or a command-line flag, not shown
                format!("- path: {quoted}{size}")
            })
            .collect::<Vec<_>>()
            .join("\n");
        // i18n-exempt: read by the model or a command-line flag, not shown
        pictures.push_str(&format!("\n\n## Pictures prepared for file.import\nThese copies have a plain background made clear so only the drawing is traced. Use exactly the quoted path value as file.import.path; text outside the quotes is not part of the filename.\n{files}"));
    }
    if let Some(look) = look {
        // i18n-exempt: read by the model, not shown
        pictures.push_str(&format!("\n\n## Check your work\nYour steps ran. This picture is the current frame as it looks now: {}\nLook at it and compare it with what the person asked and their reference picture. Check the whole silhouette and every joint for background remnants, missing pieces, rectangular cuts, holes, doubled or broken outlines, detached parts, wrong scale or colour, and incorrect front/behind order. Test that the subject remains recognisable and that the requested motion suits its type. If anything is wrong, send the smallest steps that fix it (edit.undo takes back a step). If there is more to do, such as posing the parts you built, send those steps. If it is right and finished, answer in one sentence with no block.", look.display()));
    }
    // i18n-exempt: read by the model, not shown
    format!("{INSTRUCTIONS}\n\n{DRAWING}\n\n## AniCraft commands (id: params)\n{}\n\n## The document now\n{state}{pictures}\n\n## The conversation so far (answer the last message)\n{}\n", catalog(), transcript(turns))
}

/// Whether a message asks for something drawn or animated (or brings a picture): such answers
/// get more thought and a look at the frame afterwards.
pub fn wants_drawing(message: &str, has_pictures: bool) -> bool {
    // i18n-exempt: words matched in the person's message, not shown
    const WORDS: [&str; 18] = ["draw", "creat", "animat", "character", "walk", "jump", "bounce", "cycle", "scene", "sketch", "illustrat", "design", "paint", "pose", "person", "girl", "boy", "logo"];
    let m = message.to_lowercase();
    has_pictures || WORDS.iter().any(|w| m.contains(w))
}

/// A picture saved in the app's folder for it to look at, as `name`.
pub fn save_picture(pic: &Picture, name: &str) -> Option<PathBuf> {
    let dir = work_dir().ok()?.join("attachments");
    std::fs::create_dir_all(&dir).ok()?;
    let path = dir.join(name);
    std::fs::write(&path, base64_decode(&pic.data)?).ok()?;
    Some(path)
}

/// The attached pictures copied into `dir` (the folder file.import may read) as
/// `reference-1.png` and on: PNG, with a plain background made clear ([`clear_background`]) so
/// Trace Bitmap traces only the drawing. Returned paths are exact filenames suitable for
/// `file.import`; display notes must never be appended to them.
pub fn import_copies(pictures: &[Picture], dir: Option<&Path>) -> Vec<PathBuf> {
    let Some(dir) = dir else { return Vec::new() };
    if pictures.iter().all(|p| p.data.is_empty()) || std::fs::create_dir_all(dir).is_err() {
        return Vec::new();
    }
    pictures
        .iter()
        .enumerate()
        .filter_map(|(i, p)| {
            let png = anicraft_doc::image_to_png(base64_decode(&p.data)?).ok()?;
            let mut px = anicraft_doc::decode_png(&png)?;
            clear_background(&mut px);
            let out = anicraft_doc::encode_png(px.width, px.height, &px.rgba)?;
            // i18n-exempt: a file's name on disk
            let path = dir.join(format!("reference-{}.png", i + 1));
            std::fs::write(&path, out).ok()?;
            Some(path)
        })
        .collect()
}

/// Makes a plain background clear: when most of the picture's edge is one colour, every pixel of
/// that colour joined to the edge becomes transparent (a photo, with no plain edge, is left as it is).
pub fn clear_background(px: &mut anicraft_doc::Pixels) {
    const NEAR: i32 = 60;
    let (w, h) = (px.width as usize, px.height as usize);
    if w < 3 || h < 3 || px.rgba.len() != w * h * 4 {
        return;
    }
    let colour = |px: &anicraft_doc::Pixels, i: usize| [px.rgba[i * 4] as i32, px.rgba[i * 4 + 1] as i32, px.rgba[i * 4 + 2] as i32];
    let edge: Vec<usize> = (0..w).flat_map(|x| [x, (h - 1) * w + x]).chain((0..h).flat_map(|y| [y * w, y * w + w - 1])).collect();
    let bg = colour(px, 0);
    let like = |c: [i32; 3]| (c[0] - bg[0]).abs() + (c[1] - bg[1]).abs() + (c[2] - bg[2]).abs() < NEAR;
    if edge.iter().filter(|&&i| like(colour(px, i))).count() * 10 < edge.len() * 9 {
        return;
    }
    let mut seen = vec![false; w * h];
    let mut todo: Vec<usize> = edge.into_iter().filter(|&i| like(colour(px, i))).collect();
    while let Some(i) = todo.pop() {
        if seen[i] {
            continue;
        }
        seen[i] = true;
        px.rgba[i * 4 + 3] = 0;
        let (x, y) = (i % w, i / w);
        let near = [(x > 0).then(|| i - 1), (x + 1 < w).then(|| i + 1), (y > 0).then(|| i - w), (y + 1 < h).then(|| i + w)];
        for j in near.into_iter().flatten() {
            if !seen[j] && like(colour(px, j)) {
                todo.push(j);
            }
        }
    }
}

/// Standard or URL-safe base64, padding optional.
fn base64_decode(s: &str) -> Option<Vec<u8>> {
    let val = |c: u8| -> Option<u32> {
        match c {
            b'A'..=b'Z' => Some(u32::from(c - b'A')),
            b'a'..=b'z' => Some(u32::from(c - b'a') + 26),
            b'0'..=b'9' => Some(u32::from(c - b'0') + 52),
            b'+' | b'-' => Some(62),
            b'/' | b'_' => Some(63),
            _ => None,
        }
    };
    let bytes: Vec<u8> = s.bytes().filter(|c| !c.is_ascii_whitespace() && *c != b'=').collect();
    let mut out = Vec::with_capacity(bytes.len() * 3 / 4);
    for chunk in bytes.chunks(4) {
        let mut acc = 0u32;
        for (i, &c) in chunk.iter().enumerate() {
            acc |= val(c)? << (18 - 6 * i);
        }
        out.push((acc >> 16) as u8);
        if chunk.len() > 2 {
            out.push((acc >> 8) as u8);
        }
        if chunk.len() > 3 {
            out.push(acc as u8);
        }
    }
    Some(out)
}

/// The attached pictures as files in the app's folder (`attachments/`), for it to look at.
pub fn picture_files(pictures: &[Picture]) -> Vec<PathBuf> {
    let Ok(dir) = work_dir().map(|d| d.join("attachments")) else { return Vec::new() };
    let _ = std::fs::remove_dir_all(&dir);
    if pictures.iter().all(|p| p.data.is_empty()) || std::fs::create_dir_all(&dir).is_err() {
        return Vec::new();
    }
    pictures
        .iter()
        .enumerate()
        .filter_map(|(i, p)| {
            let ext = p.mime.rsplit('/').next().unwrap_or("png").replace("jpeg", "jpg");
            let path = dir.join(format!("picture-{}.{ext}", i + 1));
            std::fs::write(&path, base64_decode(&p.data)?).ok()?;
            Some(path)
        })
        .collect()
}

/// An answer split into its words and its steps (if it has a block): `Err` says why the
/// block couldn't be read.
pub fn parse(answer: &str) -> (String, Option<Result<Vec<Value>, String>>) {
    let Some(at) = answer.find(FENCE) else { return (answer.trim().to_string(), None) };
    let after = &answer[at + FENCE.len()..];
    let Some(end) = after.find("```") else {
        return (answer[..at].trim().to_string(), Some(Err(tr!("the block of steps wasn't closed").into())));
    };
    let words = format!("{}\n{}", answer[..at].trim(), after[end + 3..].trim()).trim().to_string();
    let steps = match serde_json::from_str::<Value>(after[..end].trim()) {
        Ok(Value::Array(list)) => Ok(list),
        Ok(Value::Object(o)) => o.get("steps").and_then(Value::as_array).cloned().ok_or_else(|| tr!("the steps weren't a list").to_string()),
        Ok(_) => Err(tr!("the steps weren't a list").into()),
        Err(e) => Err(e.to_string()),
    };
    let steps = steps.and_then(|list| if list.iter().all(|s| s.get("command").and_then(Value::as_str).is_some()) { Ok(list) } else { Err(tr!("a step had no command").into()) });
    (words, Some(steps))
}

/// The app's answer as the window's reply: its words, and its steps as one run of
/// `anicraft_run_script`.
pub fn reply(answer: &str, round: usize, usage: Option<Usage>) -> Reply {
    let (mut text, steps) = parse(answer);
    let calls = match steps {
        Some(Ok(list)) if !list.is_empty() => vec![Call { id: format!("app_{round}"), name: "anicraft_run_script".into(), args: json!({"steps": list}) }],
        Some(Err(why)) => {
            text.push_str(&format!("\n\n{}", tr!("(AniCraft couldn't read the steps in this answer: {reason})", reason = why)));
            Vec::new()
        }
        _ => Vec::new(),
    };
    Reply { text, calls, raw: None, usage }
}

/// The folder the app runs in: empty of anything of the person's.
fn work_dir() -> Result<PathBuf, String> {
    // i18n-exempt: a folder's name on disk
    let dir = crate::platform::config_dir().ok_or_else(|| tr!("there is no settings folder").to_string())?.join("Assistant app");
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    Ok(dir)
}

/// Codex's count in its log: "tokens used" with the number after it.
fn codex_tokens(log: &str) -> Option<Usage> {
    // i18n-exempt: text Codex prints in its log, matched as is
    const MARK: &str = "tokens used";
    let at = log.rfind(MARK)?;
    let digits: String = log[at + MARK.len()..].chars().skip_while(|c| !c.is_ascii_digit()).take_while(|c| c.is_ascii_digit() || *c == ',').filter(char::is_ascii_digit).collect();
    digits.parse().ok().map(|total| Usage { total, ..Usage::default() })
}

/// Claude Code's JSON answer (`--output-format json`): its text, and its tokens.
fn claude_json(out: &str) -> Option<(String, Option<Usage>)> {
    let v: Value = serde_json::from_str(out.trim()).ok()?;
    let text = v.get("result")?.as_str()?.to_string();
    Some((text, crate::assistant_net::usage_anthropic(&v)))
}

/// Antigravity models may encode their effort in the model id (for example
/// `gemini-3.8-flash-high`). Passing `--effort` as well is an error, so only supply AniCraft's
/// default when the selected model leaves the choice open.
fn antigravity_effort(model: &str, deep: bool) -> Option<&'static str> {
    let has_effort = model.rsplit('-').next().is_some_and(|word| matches!(word, "low" | "medium" | "high" | "xhigh" | "max"));
    (!has_effort).then_some(if deep { "medium" } else { "low" })
}

/// Polls recent transcript entries from Antigravity's trajectory folder to stream live steps into `live_log`.
fn check_antigravity_progress(
    last_seen_step: &mut usize,
    live_log: &Option<Arc<std::sync::Mutex<Vec<String>>>>,
    ctx: &Option<egui::Context>,
) {
    let home = std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME")).map(PathBuf::from);
    let Some(h) = home else { return };
    let brain_dir = h.join(".gemini").join("antigravity-cli").join("brain");
    let Ok(entries) = std::fs::read_dir(&brain_dir) else { return };

    let mut newest_file: Option<PathBuf> = None;
    let mut newest_time = std::time::SystemTime::UNIX_EPOCH;

    for entry in entries.flatten() {
        let p = entry.path().join(".system_generated").join("logs").join("transcript.jsonl");
        if let Ok(meta) = p.metadata() {
            if let Ok(mtime) = meta.modified() {
                if mtime > newest_time {
                    if let Ok(elapsed) = mtime.elapsed() {
                        if elapsed.as_secs() < 1800 {
                            newest_time = mtime;
                            newest_file = Some(p);
                        }
                    }
                }
            }
        }
    }

    let Some(path) = newest_file else { return };
    let Ok(content) = std::fs::read_to_string(&path) else { return };

    let mut new_lines = Vec::new();
    for line in content.lines() {
        let Ok(v) = serde_json::from_str::<Value>(line) else { continue };
        let step = v.get("step_index").and_then(|s| s.as_u64()).unwrap_or(0) as usize;
        if step > *last_seen_step {
            *last_seen_step = step;
            let mut desc = String::new();
            if let Some(calls) = v.get("tool_calls").and_then(|c| c.as_array()) {
                for c in calls {
                    if let Some(summary) = c.get("args").and_then(|a| a.get("toolSummary")).and_then(|s| s.as_str()) {
                        let clean = summary.trim_matches('"').trim();
                        if !clean.is_empty() {
                            desc = clean.to_string();
                            break;
                        }
                    } else if let Some(name) = c.get("name").and_then(|n| n.as_str()) {
                        desc = name.to_string();
                        break;
                    }
                }
            } else if let Some(text) = v.get("content").and_then(|c| c.as_str()) {
                let first = text.lines().next().unwrap_or("").trim();
                if !first.is_empty() && !first.starts_with("```") {
                    desc = first.to_string();
                }
            }
            if !desc.is_empty() {
                let short: String = desc.chars().take(80).collect();
                new_lines.push(format!("Step {step}: {short}"));
            }
        }
    }

    if !new_lines.is_empty() {
        if let Some(log) = live_log {
            if let Ok(mut l) = log.lock() {
                l.extend(new_lines);
            }
            if let Some(c) = ctx {
                c.request_repaint();
            }
        }
    }
}

/// `deep`: a drawing, which gets more thought (slower, but the result is much better).
pub fn run(
    provider: &str,
    program: &Path,
    model: &str,
    prompt: String,
    images: &[PathBuf],
    deep: bool,
    cancel: Arc<AtomicBool>,
    live_log: Option<Arc<std::sync::Mutex<Vec<String>>>>,
    ctx: Option<egui::Context>,
) -> Result<(String, Option<Usage>), String> {
    // Tests click every control: they never start a program, open a terminal or go online.
    if cfg!(test) {
        return Err(String::new());
    }
    if let Some(log) = &live_log {
        if let Ok(mut l) = log.lock() {
            l.clear();
            l.push(tr!("Started assistant background task...").into());
        }
        if let Some(c) = &ctx {
            c.request_repaint();
        }
    }
    let dir = work_dir()?;
    let mut cmd = command(program);
    let model = model.trim();
    let chosen = !model.is_empty() && model != "default";
    // i18n-exempt: command-line flags
    match provider {
        "claude-code" => {
            // JSON: the answer with the tokens it used. Only the Read tool (to look at the pictures)
            // and no MCP servers: by default Claude Code loads every tool, plug-in and server the
            // person has set up into each run, which made a round read about 190,000 tokens
            // instead of about 56,000, and take twice as long.
            // i18n-exempt: read by the model or a command-line flag, not shown
            cmd.args(["-p", "--output-format", "json", "--tools", "Read", "--strict-mcp-config"]);
            if chosen {
                cmd.args(["--model", model]);
            }
        }
        "codex" => {
            // The answer comes on standard output (its progress goes to standard error). Not
            // `--output-last-message`: Codex refuses to write that file in some folders ("path
            // contains a reparse point"). Low reasoning effort for small edits, where answers
            // come several times faster; medium for a drawing, which needs the planning.
            let effort = if deep { "model_reasoning_effort=medium" } else { "model_reasoning_effort=low" };
            cmd.args(["exec", "--skip-git-repo-check", "--sandbox", "read-only", "--color", "never", "-c", effort]);
            if chosen {
                cmd.args(["-m", model]);
            }
            for image in images {
                cmd.arg("-i").arg(image);
            }
            cmd.arg("-");
        }
        _ => {
            // Antigravity takes its message only on the command line, which is too short for
            // AniCraft's: the request goes to a file in this empty folder, and the line says read it.
            // Its sandbox keeps it from running anything on the computer.
            // i18n-exempt: command-line flags and an instruction read by the model
            cmd.arg("--sandbox");
            if let Some(effort) = antigravity_effort(model, deep) {
                cmd.args(["--effort", effort]);
            }
            // i18n-exempt: read by the model or a command-line flag, not shown
            cmd.args(["--print-timeout", "1200s", "-p=Read the file anicraft-request.md in this folder and answer it exactly as it asks. Do not create, change or delete any file."]);
            if chosen {
                cmd.args(["--model", model]);
            }
        }
    }
    let prompt = if provider == "antigravity" {
        // i18n-exempt: a file's name on disk
        std::fs::write(dir.join("anicraft-request.md"), prompt.as_bytes()).map_err(|e| e.to_string())?;
        String::new()
    } else {
        prompt
    };
    cmd.current_dir(&dir).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = cmd.spawn().map_err(|e| tr!("{program} couldn't start: {reason}", program = program.display(), reason = e))?;
    let mut stdin = child.stdin.take();
    let writer = std::thread::spawn(move || {
        if let Some(s) = stdin.as_mut() {
            let _ = s.write_all(prompt.as_bytes());
        }
    });
    let log_c = live_log.clone();
    let ctx_c = ctx.clone();
    let read_all = move |pipe: Option<Box<dyn Read + Send>>| {
        let log = log_c.clone();
        let ctx = ctx_c.clone();
        std::thread::spawn(move || {
            let mut buf = String::new();
            if let Some(p) = pipe {
                let reader = std::io::BufReader::new(p);
                for line in std::io::BufRead::lines(reader).flatten() {
                    buf.push_str(&line);
                    buf.push('\n');
                    let t = line.trim();
                    if !t.is_empty() && !t.starts_with("```") && !t.starts_with("{\"") && !t.starts_with('[') {
                        if let Some(l) = &log {
                            if let Ok(mut list) = l.lock() {
                                if list.len() < 120 {
                                    list.push(t.to_string());
                                }
                            }
                            if let Some(c) = &ctx {
                                c.request_repaint();
                            }
                        }
                    }
                }
            }
            buf
        })
    };
    let out = read_all(child.stdout.take().map(|p| Box::new(p) as Box<dyn Read + Send>));
    let err = read_all(child.stderr.take().map(|p| Box::new(p) as Box<dyn Read + Send>));
    let started = Instant::now();
    let mut last_seen_step = 0usize;
    let mut last_poll = Instant::now();
    let status = loop {
        if cancel.load(Ordering::Relaxed) {
            let _ = child.kill();
            let _ = child.wait();
            return Err(tr!("stopped").into());
        }
        if started.elapsed() > TIMEOUT {
            let _ = child.kill();
            let _ = child.wait();
            return Err(tr!("the app took longer than 20 minutes").into());
        }
        match child.try_wait() {
            Ok(Some(s)) => break s,
            Ok(None) => {
                if provider == "antigravity" && last_poll.elapsed() >= Duration::from_millis(300) {
                    last_poll = Instant::now();
                    check_antigravity_progress(&mut last_seen_step, &live_log, &ctx);
                }
                std::thread::sleep(Duration::from_millis(100));
            }
            Err(e) => return Err(e.to_string()),
        }
    };
    let _ = writer.join();
    let stdout = out.join().unwrap_or_default();
    let stderr = err.join().unwrap_or_default();
    if !status.success() {
        let said = if stderr.trim().is_empty() { stdout.trim() } else { stderr.trim() };
        let tail: String = said.chars().rev().take(ERROR_CHARS).collect::<Vec<_>>().into_iter().rev().collect();
        return Err(tr!("the app stopped with a problem (are you signed in? Press Sign in in the settings): {reason}", reason = tail));
    }
    let (answer, usage) = match provider {
        "claude-code" => claude_json(&stdout).unwrap_or((stdout, None)),
        "codex" => (stdout, codex_tokens(&stderr)),
        _ => (stdout, None),
    };
    if answer.trim().is_empty() {
        return Err(tr!("the app gave no answer").into());
    }
    Ok((answer, usage))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Words and steps come apart; a block that can't be read says why, and runs nothing.
    #[test]
    fn an_answer_splits_into_words_and_steps() {
        let r = reply("Drawing a ball.\n```anicraft-steps\n[{\"command\": \"draw.oval\", \"params\": {\"x\": 1}}]\n```\nDone.", 0, None);
        assert_eq!(r.calls.len(), 1);
        assert_eq!(r.calls[0].name, "anicraft_run_script");
        assert_eq!(r.calls[0].args["steps"][0]["command"], "draw.oval");
        assert!(r.text.contains("Drawing a ball.") && r.text.contains("Done.") && !r.text.contains("anicraft-steps"));
        assert!(reply("Just words.", 0, None).calls.is_empty());
        let bad = reply("Oops\n```anicraft-steps\n[{\"params\": {}}]\n```", 0, None);
        assert!(bad.calls.is_empty() && bad.text.contains("couldn't read"));
    }

    /// A picture attached in the chat comes back out of its base64 as the same bytes.
    #[test]
    fn base64_comes_back_as_the_same_bytes() {
        let bytes: Vec<u8> = (0..=255).collect();
        assert_eq!(base64_decode(&anicraft_doc::base64_encode(&bytes)).as_deref(), Some(&bytes[..]));
        assert_eq!(base64_decode("SGk=").as_deref(), Some(&b"Hi"[..]));
        assert!(base64_decode("@@@@").is_none());
    }

    /// The model must receive a real import filename. Dimensions or other display notes appended
    /// to the `PathBuf` make `file.import` fail because that file does not exist.
    #[test]
    fn prepared_picture_paths_are_exact_import_filenames() {
        let dir = std::env::temp_dir().join(format!("anicraft-picture-path-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let png = anicraft_doc::encode_png(2, 2, &[255; 2 * 2 * 4]).unwrap();
        let picture = Picture { name: "child.png".into(), mime: "image/png".into(), data: anicraft_doc::base64_encode(&png) };

        let imports = import_copies(&[picture], Some(&dir));
        let expected = dir.join("reference-1.png");
        assert_eq!(imports, std::slice::from_ref(&expected));
        assert!(expected.is_file());

        let text = prompt("[state]", &[Turn::user("Animate this child")], &[], &imports, None);
        let quoted = serde_json::to_string(&expected.display().to_string()).unwrap();
        assert!(text.contains(&format!("path: {quoted}")));
        assert!(text.contains("pixels: 2x2"));
        // Only the path line: the command list itself says "px)" (camera.set's "stage px)").
        assert!(!text.lines().any(|l| l.starts_with("- path:") && l.contains(" px)")), "display metadata must not become part of the path");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn versions_are_read_and_compared() {
        assert_eq!(version_in("codex-cli 0.39.0").as_deref(), Some("0.39.0"));
        assert_eq!(version_in("2.1.4 (Claude Code)").as_deref(), Some("2.1.4"));
        assert_eq!(version_in("no version"), None);
        assert!(older("0.9.0", "0.10.0") && !older("1.2.3", "1.2.3") && !older("2.0.0", "1.9.9"));
    }

    /// The tokens an app used are read from what it prints.
    #[test]
    fn apps_token_counts_are_read() {
        assert_eq!(codex_tokens("[...] tokens used\n8,328\n").map(|u| u.total), Some(8328));
        assert_eq!(codex_tokens("no count"), None);
        let (text, usage) = claude_json(r#"{"type":"result","result":"Done.","usage":{"input_tokens":5,"output_tokens":7}}"#).unwrap();
        assert_eq!((text.as_str(), usage.map(Usage::all)), ("Done.", Some(12)));
    }

    /// An effort-bearing Antigravity model is the authority; a second flag would make the CLI
    /// reject the request. Claude Code never receives an effort flag in `run`.
    #[test]
    fn antigravity_model_effort_is_not_overridden() {
        assert_eq!(antigravity_effort("default", false), Some("low"));
        assert_eq!(antigravity_effort("gemini-3.8-pro", true), Some("medium"));
        for effort in ["low", "medium", "high", "xhigh", "max"] {
            assert_eq!(antigravity_effort(&format!("gemini-3.8-flash-{effort}"), false), None);
            assert_eq!(antigravity_effort(&format!("gemini-3.8-flash-{effort}"), true), None);
        }
    }

    /// The app is told every command and what happened to its last steps.
    #[test]
    fn the_prompt_carries_the_commands_the_document_and_the_conversation() {
        let turns = vec![
            Turn::user("draw a ball"),
            Turn::Assistant { text: "Drawing.".into(), calls: vec![Call { id: "a".into(), name: "anicraft_run_script".into(), args: json!({"steps": [{"command": "draw.oval"}]}) }], raw: None, usage: None },
            Turn::Results(vec![crate::assistant_net::ToolOut { call_id: "a".into(), text: "draw.oval: missing x".into(), is_error: true, png: None }]),
        ];
        let p = prompt("[state: 2 layers]", &turns, &[], &[], None);
        assert!(p.contains("draw.rect:") && p.contains("[state: 2 layers]") && p.contains("Person: draw a ball"));
        assert!(p.contains("steps sent: draw.oval") && p.contains("failed: draw.oval: missing x"));
        assert!(!p.contains("view.assistant:"), "the app isn't told to open its own chat");
        assert!(p.contains("file.import:") && !p.contains("file.save:"), "it may import a reference picture, nothing else from files");
        assert!(!p.contains("Check your work") && p.contains("walk cycle"));
        let look = prompt("[state]", &turns, &[], &[PathBuf::from("reference-1.png")], Some(Path::new("frame-now.png")));
        assert!(look.contains("Check your work") && look.contains("frame-now.png") && look.contains("reference-1.png"));
    }

    /// A plain background joined to the edge becomes clear; the same colour inside the drawing stays.
    #[test]
    fn a_plain_background_is_cleared_for_tracing() {
        // 5x5 white, a red ring at 1..=3 with white inside it at (2, 2).
        let mut rgba = vec![255u8; 5 * 5 * 4];
        for (x, y) in [(1, 1), (2, 1), (3, 1), (1, 2), (3, 2), (1, 3), (2, 3), (3, 3)] {
            let i = (y * 5 + x) * 4;
            rgba[i..i + 3].copy_from_slice(&[255, 0, 0]);
        }
        let mut px = anicraft_doc::Pixels { width: 5, height: 5, rgba };
        clear_background(&mut px);
        let alpha = |x: usize, y: usize| px.rgba[(y * 5 + x) * 4 + 3];
        assert_eq!(alpha(0, 0), 0, "the background is clear");
        assert_eq!(alpha(1, 1), 255, "the drawing stays");
        assert_eq!(alpha(2, 2), 255, "white inside the drawing stays");
    }

    /// A varied edge is a scene or photograph, not a plain backdrop: background removal must not
    /// punch arbitrary transparent holes into it.
    #[test]
    fn a_varied_background_is_left_intact() {
        let mut rgba = Vec::new();
        for y in 0..5u8 {
            for x in 0..5u8 {
                rgba.extend_from_slice(&[x * 40, y * 40, x.wrapping_add(y) * 20, 255]);
            }
        }
        let before = rgba.clone();
        let mut px = anicraft_doc::Pixels { width: 5, height: 5, rgba };
        clear_background(&mut px);
        assert_eq!(px.rgba, before);
    }

    /// Drawing requests (or a picture) get more thought and a look at the frame; small edits don't.
    #[test]
    fn drawing_requests_are_told_apart() {
        assert!(wants_drawing("Draw a red ball and make it bounce", false));
        assert!(wants_drawing("create this character and animate it walking", false));
        assert!(wants_drawing("like this", true));
        assert!(!wants_drawing("delete the second layer", false));
    }

    /// Every answer reads the command list first: it holds what drawing and animating need, a
    /// fraction of the whole (files, preferences and long explanations are left out).
    #[test]
    fn the_command_list_is_short_and_has_what_drawing_needs() {
        let c = catalog();
        assert!(c.contains("draw.rect:") && c.contains("timeline.") && c.contains("layer."));
        assert!(!c.contains("\nfile.") && !c.contains("\nprefs."), "no files or preferences");
        assert!(c.len() < 60_000, "the list grew to {} characters", c.len());
    }
}
