//! A character from a picture, on proper layers (docs/plans/character-from-picture.md, step 1).
//!
//! The person attaches a picture and asks to draw it. AniCraft traces the picture itself, lists
//! the traced shapes (id, colour, box) and asks the AI service once, in a short request, only to
//! label them (hair, face, eyes, …) and to give the joint points. AniCraft then moves each part's
//! shapes to a layer of its own by id, splits every limb at its joints into three symbols turning
//! about them, and fits the character on the stage: one undo step. The AI never draws or cuts, so
//! every service gives the same result, in one short call.

use crate::app::App;
use crate::assistant_net::{Call, Picture, Service, Turn, Usage};
use anicraft_doc::{ElementKind, Paint};
use serde_json::{Value, json};
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::sync::{Arc, Mutex};

/// The parts the AI may name, back to front: a part named later is stacked above.
// i18n-exempt: part names, read by the model and used as layer names
const ORDER: [&str; 28] = [
    "tail", "wing_r", "leg_br", "leg_fr", "leg_r", "arm_r", "ear_r", "lower_body", "body", "torso", "leg_bl", "leg_fl", "leg_l", "neck", "arm_l", "wing_l",
    "ear_l", "head", "face", "eye_l", "eye_r", "eyebrow_l", "eyebrow_r", "nose", "beak", "mouth", "hair", "other",
];

/// Parts split at their joints into three, and the names of the three (from the body out).
fn segments(part: &str) -> Option<[&'static str; 3]> {
    // i18n-exempt: layer name parts
    match part {
        p if p.starts_with("arm_") => Some(["upper", "lower", "hand"]),
        p if p.starts_with("leg_") => Some(["upper", "lower", "foot"]),
        p if p.starts_with("wing_") => Some(["upper", "lower", "tip"]),
        "tail" => Some(["base", "mid", "tip"]),
        _ => None,
    }
}

/// Most shapes listed to the AI: a picture traced into more is mostly specks.
const MAX_SHAPES: usize = 800;
/// Smaller shapes (in square pixels of their box) are specks the AI needn't see.
const MIN_SHAPE_AREA: f32 = 16.0;

/// Whether a message is for this: a picture attached to it, a request to draw or create from it,
/// and not one to keep the picture's own pixels (the warp mesh way).
pub fn wanted(message: &str, has_pictures: bool) -> bool {
    let m = message.to_lowercase();
    // i18n-exempt: words matched in the person's message, not shown
    let keep_pixels = ["warp", "mesh", "exact pixel", "same pixel", "bitmap"].iter().any(|w| m.contains(w));
    has_pictures && !keep_pixels && crate::assistant_cli::wants_drawing(&m, false)
}

/// Whether the message also asks for motion, which the usual exchange then adds to the layers.
pub fn wants_motion(message: &str) -> bool {
    let m = message.to_lowercase();
    // i18n-exempt: words matched in the person's message, not shown
    ["animat", "walk", "run", "jump", "wave", "dance", "move", "fly", "blink", "talk"].iter().any(|w| m.contains(w))
}

/// One traced shape, as the AI is told it.
#[derive(Clone, Debug, PartialEq)]
pub struct Shape {
    pub id: u64,
    pub colour: String,
    pub bounds: [f32; 4],
}

/// The request: the picture, the shapes, the part names and the answer's form.
pub fn label_prompt(picture: &str, (w, h): (u32, u32), shapes: &[Shape]) -> String {
    let lines: Vec<String> = shapes.iter().map(|s| format!("{} {} {:.0},{:.0},{:.0},{:.0}", s.id, s.colour, s.bounds[0], s.bounds[1], s.bounds[2], s.bounds[3])).collect();
    format!(
        // i18n-exempt: read by the model, not shown
        "Look at the picture file {picture} ({w}x{h} px). It was traced into the coloured shapes listed below \
(one per line: id, fill colour, box x0,y0,x1,y1 in the picture's pixels). You only label them: do not draw or \
change anything, and use no tools other than opening the picture.\n\n\
1. Say what the subject is: person, animal, bird or object.\n\
2. Give every shape id one part name from: {parts}.\n\
   _l and _r are the left and right side of the picture. For a four-legged animal: leg_fl, leg_fr (front), \
leg_bl, leg_br (back). A sleeve belongs to its arm; a shoe or sock to its leg; the shirt or dress to torso \
(body for an animal or bird); shorts, trousers or a skirt to lower_body (AniCraft splits it between the legs); \
outlines and shading go with the part they outline; scenery, ground, shadows on the ground and other figures \
to background (removed); anything else of the character to other.\n\
3. Give the joints in the picture's pixels, three points from the body out for each limb that is there: \
arm: shoulder, elbow, wrist; leg: hip, knee, ankle (the ankle just above the shoe); wing: shoulder, wrist \
bend, tip start; tail: base, middle, tip start. Also the neck point.\n\n\
Answer with only this JSON, no other text:\n\
{{\"kind\": \"person\", \"parts\": {{\"<id>\": \"<part>\", ...}}, \"joints\": {{\"arm_l\": [[x,y],[x,y],[x,y]], ..., \"neck\": [x,y]}}}}\n\n\
Shapes:\n{list}\n",
        parts = ORDER.join(", "),
        list = lines.join("\n"),
    )
}

/// The AI's answer: each shape's part, and the joints.
#[derive(Debug, Default, PartialEq)]
pub struct Labels {
    pub kind: String,
    pub parts: Vec<(u64, String)>,
    pub joints: std::collections::BTreeMap<String, Vec<[f32; 2]>>,
}

/// Reads the answer (its first `{` to its last `}`); part names not in [`ORDER`] become "other".
pub fn parse_labels(answer: &str) -> Result<Labels, String> {
    let (Some(a), Some(b)) = (answer.find('{'), answer.rfind('}')) else { return Err(tr!("the answer had no labels").into()) };
    let v: Value = serde_json::from_str(&answer[a..=b]).map_err(|e| e.to_string())?;
    let parts_v = v.get("parts").and_then(Value::as_object).ok_or_else(|| tr!("the answer had no labels").to_string())?;
    let mut parts: Vec<(u64, String)> = parts_v
        .iter()
        .filter_map(|(id, p)| {
            let id = id.trim().parse::<u64>().ok()?;
            let p = p.as_str()?.trim().to_lowercase();
            // i18n-exempt: a part name
            Some((id, if ORDER.contains(&p.as_str()) || p == "background" { p } else { "other".to_string() }))
        })
        .collect();
    parts.sort();
    let point = |p: &Value| -> Option<[f32; 2]> { Some([p.get(0)?.as_f64()? as f32, p.get(1)?.as_f64()? as f32]) };
    let mut joints = std::collections::BTreeMap::new();
    for (k, j) in v.get("joints").and_then(Value::as_object).into_iter().flatten() {
        let pts: Vec<[f32; 2]> = match j.get(0) {
            Some(Value::Array(_)) => j.as_array().into_iter().flatten().filter_map(point).collect(),
            _ => point(j).into_iter().collect(),
        };
        if !pts.is_empty() {
            joints.insert(k.clone(), pts);
        }
    }
    Ok(Labels { kind: v.get("kind").and_then(Value::as_str).unwrap_or_default().to_string(), parts, joints })
}

/// The labelling call's answer: the text and the tokens it used.
type Answer = Receiver<Result<(String, Option<Usage>), String>>;

/// Where the work stands.
pub enum Stage {
    /// Not started: the picture is prepared on a thread (next frame).
    Start,
    /// The picture is being prepared: `Some` is the character cut out (a plain background
    /// cleared, or a busy one removed with rembg); `None`: a busy background and no rembg.
    Prepare(Receiver<Result<Option<Vec<u8>>, String>>),
    /// The AI is giving the main character's box (busy background, no rembg).
    Box(Answer),
    /// The AI is labelling the shapes.
    Label(Answer),
}

/// A character being built from a picture in one chat.
pub struct Job {
    pub stage: Stage,
    pub message: String,
    pub picture: Picture,
    pub service: Service,
    pub provider: &'static str,
    pub cancel: Arc<AtomicBool>,
    pub log: Arc<Mutex<Vec<String>>>,
    /// The traced layer (0 before tracing).
    source: u64,
}

impl Job {
    pub fn new(message: String, picture: Picture, service: Service, provider: &'static str, cancel: Arc<AtomicBool>, log: Arc<Mutex<Vec<String>>>) -> Job {
        Job { stage: Stage::Start, message, picture, service, provider, cancel, log, source: 0 }
    }

    fn say(&self, line: String) {
        if let Ok(mut l) = self.log.lock() {
            l.push(line);
        }
    }
}

/// How a step ended.
pub enum Outcome {
    /// Still going.
    Going(Job),
    /// Built: what to tell the person, the tokens the label call used, and whether to go on to
    /// the motion the message asked for.
    Built { text: String, usage: Option<Usage>, motion: bool },
    /// Couldn't: why (the usual exchange takes over).
    Failed(String),
}

/// Runs a command on the window's document, inside the files folder like the AI's own steps.
fn cmd(app: &mut App, id: &str, params: Value) -> Result<Value, String> {
    // i18n-exempt: a tool name
    let call = Call { id: "character".into(), name: "anicraft_run".into(), args: json!({"command": id, "params": params}) };
    let out = crate::assistant::run_tool(app, &call);
    if out.is_error {
        return Err(out.text);
    }
    Ok(serde_json::from_str::<Value>(&out.text).ok().and_then(|v| v.get("result").cloned()).unwrap_or(Value::Null))
}

fn layer_now(app: &App) -> u64 {
    app.s.layer.0
}

/// The traced shapes on `layer`: id, colour, bounds; the biggest first, specks left out.
fn shapes_on(app: &App, layer: u64) -> Vec<Shape> {
    let l = anicraft_doc::LayerId(layer);
    let area = |s: &Shape| (s.bounds[2] - s.bounds[0]) * (s.bounds[3] - s.bounds[1]);
    let mut out: Vec<Shape> = app
        .s
        .elements_on(l)
        .iter()
        .filter_map(|e| {
            let ElementKind::Shape(sh) = &e.kind else { return None };
            let colour = match (&sh.fill, &sh.stroke) {
                (Some(Paint::Solid(c)), _) => c.to_hex(),
                (_, Some(st)) => st.color.to_hex(),
                // i18n-exempt: a word read by the model
                _ => "gradient".to_string(),
            };
            let b = app.s.element_bounds_on(l, e.id);
            if b.is_empty() {
                return None;
            }
            Some(Shape { id: e.id.0, colour, bounds: [b.min.x, b.min.y, b.max.x, b.max.y] })
        })
        .filter(|s| area(s) >= MIN_SHAPE_AREA)
        .collect();
    out.sort_by(|a, b| area(b).total_cmp(&area(a)));
    out.truncate(MAX_SHAPES);
    out
}

/// One step of the job, run each frame from the chat's poll.
pub fn step(app: &mut App, ctx: &egui::Context, mut job: Job) -> Outcome {
    let stage = std::mem::replace(&mut job.stage, Stage::Start);
    match stage {
        Stage::Start => {
            job.say(tr!("Cutting the character out of the picture…").into());
            let (tx, rx) = channel();
            let picture = job.picture.clone();
            std::thread::spawn(move || {
                let _ = tx.send(prepare(&picture));
            });
            job.stage = Stage::Prepare(rx);
            Outcome::Going(job)
        }
        Stage::Prepare(rx) => match rx.try_recv() {
            Ok(Ok(Some(png))) => trace_and_ask(app, ctx, job, png),
            Ok(Ok(None)) => {
                // A busy background and no rembg: the AI points at the character first.
                job.say(tr!("Asking {service} where the character is…", service = job.service.base_url.clone()));
                job.stage = Stage::Box(ask_box(&job));
                Outcome::Going(job)
            }
            Ok(Err(e)) => Outcome::Failed(e),
            Err(TryRecvError::Empty) => {
                job.stage = Stage::Prepare(rx);
                Outcome::Going(job)
            }
            Err(TryRecvError::Disconnected) => Outcome::Failed(tr!("the picture couldn't be prepared").into()),
        },
        Stage::Box(rx) => match rx.try_recv() {
            Ok(Ok((answer, _))) => match crop_to_answer(&job.picture, &answer) {
                Ok(png) => trace_and_ask(app, ctx, job, png),
                Err(e) => Outcome::Failed(e),
            },
            Ok(Err(e)) => Outcome::Failed(e),
            Err(TryRecvError::Empty) => {
                job.stage = Stage::Box(rx);
                Outcome::Going(job)
            }
            Err(TryRecvError::Disconnected) => Outcome::Failed(tr!("the labelling stopped").into()),
        },
        Stage::Label(rx) => match rx.try_recv() {
            Ok(Ok((answer, usage))) => match parse_labels(&answer) {
                Ok(labels) => {
                    job.say(tr!("Building the layers…").into());
                    match build(app, job.source, &labels) {
                        Ok(text) => Outcome::Built { text, usage, motion: wants_motion(&job.message) },
                        Err(e) => {
                            discard(app, job.source);
                            Outcome::Failed(e)
                        }
                    }
                }
                Err(e) => {
                    discard(app, job.source);
                    Outcome::Failed(e)
                }
            },
            Ok(Err(e)) => {
                discard(app, job.source);
                Outcome::Failed(e)
            }
            Err(TryRecvError::Empty) => {
                job.stage = Stage::Label(rx);
                Outcome::Going(job)
            }
            Err(TryRecvError::Disconnected) => {
                discard(app, job.source);
                Outcome::Failed(tr!("the labelling stopped").into())
            }
        },
    }
}

/// Traces the prepared picture and asks for the labels.
fn trace_and_ask(app: &mut App, ctx: &egui::Context, mut job: Job, png: Vec<u8>) -> Outcome {
    job.say(tr!("Tracing the picture…").into());
    match trace(app, &mut job, png) {
        Ok(rx) => {
            job.stage = Stage::Label(rx);
            ctx.request_repaint();
            Outcome::Going(job)
        }
        Err(e) => {
            discard(app, job.source);
            Outcome::Failed(e)
        }
    }
}

/// Removes the traced layer after a failure, so thousands of traced shapes aren't left behind.
fn discard(app: &mut App, source: u64) {
    if source != 0 && app.s.timeline().layer(anicraft_doc::LayerId(source)).is_some() {
        let _ = cmd(app, "layer.delete", json!({"layer": source}));
    }
}

/// Traces the prepared picture on a layer of its own, then asks for the labels on a thread. The
/// AI is shown the prepared picture, so its joints are in the traced shapes' coordinates.
fn trace(app: &mut App, job: &mut Job, png: Vec<u8>) -> Result<Answer, String> {
    let (source, size, shapes) = trace_png(app, &png)?;
    job.source = source;
    // i18n-exempt: a file's name, read by the model
    let prepared = Picture { name: "character.png".into(), mime: "image/png".into(), data: anicraft_doc::base64_encode(&png) };
    // i18n-exempt: a file's name on disk
    let shown = crate::assistant_cli::save_picture(&prepared, "character.png").ok_or_else(|| tr!("the picture couldn't be read").to_string())?;
    let prompt = label_prompt(&shown.display().to_string(), size, &shapes);
    job.say(tr!("Asking {service} to name the {count} parts…", service = job.service.base_url.clone(), count = shapes.len()));
    let (tx, rx) = channel();
    let (svc, provider, cancel) = (job.service.clone(), job.provider, job.cancel.clone());
    std::thread::spawn(move || {
        let _ = tx.send(ask(&svc, provider, prompt, &[shown], prepared, cancel));
    });
    Ok(rx)
}

/// Imports a prepared PNG on a new layer at the stage's top-left and traces it: the layer, the
/// picture's size and its traced shapes.
/// A traced picture: its layer, its size and its shapes.
type Traced = (u64, (u32, u32), Vec<Shape>);

fn trace_png(app: &mut App, png: &[u8]) -> Result<Traced, String> {
    let size = anicraft_doc::decode_png(png).map(|p| (p.width, p.height)).ok_or_else(|| tr!("the picture couldn't be read").to_string())?;
    let dir = crate::assistant::files_folder(app).ok_or_else(|| tr!("there is no folder for files").to_string())?;
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    // i18n-exempt: a file's name on disk
    let copy = dir.join("character.png");
    std::fs::write(&copy, png).map_err(|e| e.to_string())?;
    // Back at the scene, not inside a symbol, so the layers land where the person sees them.
    let _ = cmd(app, "symbol.exit", json!({"all": true}));
    app.s.begin_gesture(tr!("Character from a picture"));
    let traced = (|| -> Result<u64, String> {
        // i18n-exempt: a layer name
        cmd(app, "layer.new", json!({"name": "Source"}))?;
        let source = layer_now(app);
        cmd(app, "file.import", json!({"path": copy.display().to_string(), "x": 0, "y": 0, "layer": "active"}))?;
        cmd(app, "edit.select_all", json!({}))?;
        cmd(app, "modify.trace_bitmap", json!({"color_threshold": 60, "min_area": 20}))?;
        cmd(app, "edit.deselect", json!({}))?;
        Ok(source)
    })();
    app.s.end_gesture();
    let source = traced?;
    let shapes = shapes_on(app, source);
    if shapes.is_empty() {
        discard(app, source);
        return Err(tr!("nothing was traced from the picture").into());
    }
    Ok((source, size, shapes))
}

/// The picture with its background gone, cropped to the character: a plain background cleared,
/// a busy one removed with rembg when it is installed. `None`: busy, and no rembg.
pub fn prepare(picture: &Picture) -> Result<Option<Vec<u8>>, String> {
    let bytes = anicraft_doc::base64_decode(&picture.data).ok_or_else(|| tr!("the picture couldn't be read").to_string())?;
    let png = anicraft_doc::image_to_png(bytes).map_err(|e| e.to_string())?;
    let mut px = anicraft_doc::decode_png(&png).ok_or_else(|| tr!("the picture couldn't be read").to_string())?;
    crate::assistant_cli::clear_background(&mut px);
    let clear = px.rgba.as_chunks::<4>().0.iter().filter(|p| p[3] == 0).count();
    if clear * 20 >= px.rgba.len() / 4 {
        return Ok(cropped(&px));
    }
    let Some(cut) = rembg(&png) else { return Ok(None) };
    Ok(anicraft_doc::decode_png(&cut).and_then(|px| cropped(&px)))
}

/// `px` cropped to what is at least half opaque, with a small margin, as PNG. Fainter pixels
/// (a cut-out's haze, which tracing ignores anyway) are made clear.
fn cropped(px: &anicraft_doc::Pixels) -> Option<Vec<u8>> {
    let mut px = anicraft_doc::Pixels { width: px.width, height: px.height, rgba: px.rgba.clone() };
    for p in px.rgba.as_chunks_mut::<4>().0 {
        if p[3] < 128 {
            p[3] = 0;
        }
    }
    let (w, h) = (px.width as usize, px.height as usize);
    let (mut x0, mut y0, mut x1, mut y1) = (w, h, 0, 0);
    for y in 0..h {
        for x in 0..w {
            if px.rgba[(y * w + x) * 4 + 3] > 0 {
                x0 = x0.min(x);
                y0 = y0.min(y);
                x1 = x1.max(x + 1);
                y1 = y1.max(y + 1);
            }
        }
    }
    if x1 <= x0 || y1 <= y0 {
        return None;
    }
    let m = 4;
    let (x0, y0, x1, y1) = (x0.saturating_sub(m), y0.saturating_sub(m), (x1 + m).min(w), (y1 + m).min(h));
    let mut out = Vec::with_capacity((x1 - x0) * (y1 - y0) * 4);
    for y in y0..y1 {
        out.extend_from_slice(&px.rgba[(y * w + x0) * 4..(y * w + x1) * 4]);
    }
    anicraft_doc::encode_png((x1 - x0) as u32, (y1 - y0) as u32, &out)
}

/// rembg (MIT; a local, offline model) cuts the main subject out of a busy picture, when it is
/// installed on this computer. Its first run downloads its model once.
fn rembg(png: &[u8]) -> Option<Vec<u8>> {
    // Tests click every control: they never start a program.
    if cfg!(test) {
        return None;
    }
    let program = rembg_program()?;
    let dir = std::env::temp_dir().join(format!("anicraft-rembg-{}", std::process::id()));
    std::fs::create_dir_all(&dir).ok()?;
    // i18n-exempt: file names on disk
    let (input, output) = (dir.join("in.png"), dir.join("out.png"));
    std::fs::write(&input, png).ok()?;
    let mut c = std::process::Command::new(program);
    // i18n-exempt: command-line arguments; isnet-anime suits drawn characters
    c.args(["i", "-m", "isnet-anime"]).arg(&input).arg(&output);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        c.creation_flags(0x0800_0000);
    }
    let ok = c.status().ok()?.success();
    let cut = std::fs::read(&output).ok().filter(|_| ok);
    let _ = std::fs::remove_dir_all(&dir);
    cut
}

/// Where rembg is: on the PATH, or in a Python install's Scripts folder.
fn rembg_program() -> Option<PathBuf> {
    // i18n-exempt: a program's file name
    let name = if cfg!(windows) { "rembg.exe" } else { "rembg" };
    let mut dirs: Vec<PathBuf> = std::env::var_os("PATH").map(|p| std::env::split_paths(&p).collect()).unwrap_or_default();
    // i18n-exempt: folder names on disk
    for base in [std::env::var_os("APPDATA").map(|a| PathBuf::from(a).join("Python")), std::env::var_os("LOCALAPPDATA").map(|a| PathBuf::from(a).join("Programs").join("Python"))].into_iter().flatten() {
        if let Ok(rd) = std::fs::read_dir(&base) {
            // i18n-exempt: a folder's name
            dirs.extend(rd.flatten().map(|d| d.path().join("Scripts")));
        }
    }
    dirs.into_iter().map(|d| d.join(name)).find(|p| p.is_file())
}

/// Asks for the main character's box (a busy background, no rembg), on a thread.
fn ask_box(job: &Job) -> Answer {
    let pictures = crate::assistant_cli::picture_files(std::slice::from_ref(&job.picture));
    let size = anicraft_doc::base64_decode(&job.picture.data)
        .and_then(|b| anicraft_doc::image_to_png(b).ok())
        .and_then(|png| anicraft_doc::decode_png(&png))
        .map_or((0, 0), |p| (p.width, p.height));
    let shown = pictures.first().map(|p| p.display().to_string()).unwrap_or_default();
    let prompt = format!(
        // i18n-exempt: read by the model, not shown
        "Look at the picture file {shown} ({}x{} px). Give the box around its main character (the biggest, most central figure), \
taking in all of it: hair, hands, feet and anything it holds. Use no tools other than opening the picture. \
Answer with only this JSON: {{\"box\": [x0, y0, x1, y1]}} in the picture's pixels.",
        size.0, size.1
    );
    let (tx, rx) = channel();
    let (svc, provider, cancel, picture) = (job.service.clone(), job.provider, job.cancel.clone(), job.picture.clone());
    std::thread::spawn(move || {
        let _ = tx.send(ask(&svc, provider, prompt, &pictures, picture, cancel));
    });
    rx
}

/// The picture cropped to the box in the AI's answer (its plain background, if any, cleared).
fn crop_to_answer(picture: &Picture, answer: &str) -> Result<Vec<u8>, String> {
    let (Some(a), Some(b)) = (answer.find('{'), answer.rfind('}')) else { return Err(tr!("the answer had no box").into()) };
    let v: Value = serde_json::from_str(&answer[a..=b]).map_err(|e| e.to_string())?;
    let bx: Vec<f64> = v.get("box").and_then(Value::as_array).map(|a| a.iter().filter_map(Value::as_f64).collect()).unwrap_or_default();
    let [x0, y0, x1, y1] = bx[..] else { return Err(tr!("the answer had no box").into()) };
    let bytes = anicraft_doc::base64_decode(&picture.data).ok_or_else(|| tr!("the picture couldn't be read").to_string())?;
    let png = anicraft_doc::image_to_png(bytes).map_err(|e| e.to_string())?;
    let px = anicraft_doc::decode_png(&png).ok_or_else(|| tr!("the picture couldn't be read").to_string())?;
    let (w, h) = (px.width as usize, px.height as usize);
    let clamp = |v: f64, max: usize| (v.max(0.0) as usize).min(max);
    let (x0, y0, x1, y1) = (clamp(x0.min(x1), w), clamp(y0.min(y1), h), clamp(x0.max(x1), w), clamp(y0.max(y1), h));
    if x1 <= x0 + 8 || y1 <= y0 + 8 {
        return Err(tr!("the answer had no box").into());
    }
    let mut out = Vec::with_capacity((x1 - x0) * (y1 - y0) * 4);
    for y in y0..y1 {
        out.extend_from_slice(&px.rgba[(y * w + x0) * 4..(y * w + x1) * 4]);
    }
    let mut cut = anicraft_doc::Pixels { width: (x1 - x0) as u32, height: (y1 - y0) as u32, rgba: out };
    crate::assistant_cli::clear_background(&mut cut);
    anicraft_doc::encode_png(cut.width, cut.height, &cut.rgba).ok_or_else(|| tr!("the picture couldn't be read").to_string())
}

/// The one labelling call, through the person's service.
fn ask(svc: &Service, provider: &str, prompt: String, files: &[PathBuf], picture: Picture, cancel: Arc<AtomicBool>) -> Result<(String, Option<Usage>), String> {
    if svc.protocol == anicraft_engine::assistant::Protocol::App {
        let program = crate::assistant_cli::find(&svc.base_url).ok_or_else(|| tr!("{app} isn't installed on this computer", app = svc.base_url.clone()).to_string())?;
        return crate::assistant_cli::run(provider, &program, &svc.model, prompt, files, true, cancel, None, None);
    }
    // i18n-exempt: read by the model, not shown
    let system = "You label the parts of a traced picture for an animation program. Answer with JSON only.";
    let turns = [Turn::User { text: prompt, context: String::new(), pictures: vec![picture] }];
    crate::assistant_net::chat(svc, system, &turns, &json!([])).map(|r| (r.text, r.usage))
}

/// Builds the layers from the labels, as one undo step; returns what to tell the person, or why
/// nothing could be built.
fn build(app: &mut App, source: u64, labels: &Labels) -> Result<String, String> {
    // Back at the scene (the person may have opened a symbol meanwhile), with the traced layer.
    let _ = cmd(app, "symbol.exit", json!({"all": true}));
    if app.s.timeline().layer(anicraft_doc::LayerId(source)).is_none() {
        return Err(tr!("the traced picture's layer is gone (was it undone or deleted?)").into());
    }
    app.s.begin_gesture(tr!("Character from a picture"));
    // Scenery and other figures the AI marked as background go.
    let background: Vec<u64> = labels.parts.iter().filter(|(_, p)| p == "background").map(|(id, _)| *id).collect();
    if !background.is_empty() {
        let _ = cmd(app, "layer.select", json!({"layer": source}));
        if cmd(app, "element.select", json!({"ids": background, "layer": source})).is_ok() {
            let _ = cmd(app, "edit.delete", json!({}));
        }
    }
    let mut made: Vec<(String, u64)> = Vec::new();
    let mut problems: Vec<String> = Vec::new();
    // 1. Each part's shapes to a layer of their own, back to front, by id.
    for part in ORDER.iter().filter(|p| **p != "other") {
        let ids: Vec<u64> = labels.parts.iter().filter(|(_, p)| p == part).map(|(id, _)| *id).collect();
        if ids.is_empty() {
            continue;
        }
        let moved = (|| -> Result<u64, String> {
            cmd(app, "layer.select", json!({"layer": source}))?;
            cmd(app, "element.select", json!({"ids": ids, "layer": source}))?;
            cmd(app, "edit.cut", json!({}))?;
            cmd(app, "layer.new", json!({"name": part}))?;
            cmd(app, "edit.paste_in_place", json!({}))?;
            Ok(layer_now(app))
        })();
        match moved {
            Ok(l) => made.push((part.to_string(), l)),
            Err(e) => problems.push(format!("{part}: {e}")),
        }
    }
    let layer_of = |made: &[(String, u64)], name: &str| made.iter().find(|(n, _)| n == name).map(|(_, l)| *l);
    // 2. Shorts, trousers or a skirt: each side to its leg.
    if let (Some(lower), Some(left), Some(right)) = (layer_of(&made, "lower_body"), layer_of(&made, "leg_l"), layer_of(&made, "leg_r")) {
        let hip = |leg: &str| labels.joints.get(leg).and_then(|j| j.first()).map(|p| p[0]);
        let centre = match (hip("leg_l"), hip("leg_r")) {
            (Some(a), Some(b)) => (a + b) / 2.0,
            _ => layer_bounds(app, lower).center().x,
        };
        let split = (|| -> Result<(), String> {
            // The left half is cut with every other layer locked (the box takes nothing else),
            // then pasted into the left leg once they are open again.
            let locked = lock_all_but(app, lower);
            let _ = cmd(app, "layer.select", json!({"layer": lower}));
            let _ = cmd(app, "edit.deselect", json!({}));
            let left_cut = cmd(app, "raw.select_rect", json!({"x0": -1.0e6, "y0": -1.0e6, "x1": centre, "y1": 1.0e6})).is_ok() && cmd(app, "edit.cut", json!({})).is_ok();
            unlock(app, &locked);
            if left_cut {
                cmd(app, "layer.select", json!({"layer": left}))?;
                cmd(app, "edit.paste_in_place", json!({}))?;
            }
            // The rest is the right half.
            cmd(app, "layer.select", json!({"layer": lower, "select": true}))?;
            if cmd(app, "edit.cut", json!({})).is_ok() {
                cmd(app, "layer.select", json!({"layer": right}))?;
                cmd(app, "edit.paste_in_place", json!({}))?;
            }
            cmd(app, "layer.delete", json!({"layer": lower}))?;
            Ok(())
        })();
        match split {
            Ok(()) => made.retain(|(n, _)| n != "lower_body"),
            // i18n-exempt: a part name and the command's own error
            Err(e) => problems.push(format!("lower_body: {e}")),
        }
    }
    // 3. Each limb in three at its joints, every other layer locked while it is cut.
    let mut symbols: Vec<u64> = Vec::new();
    let limbs: Vec<(String, u64)> = made.iter().filter(|(n, _)| segments(n).is_some()).cloned().collect();
    for (limb, layer) in limbs {
        let (Some(names), Some(j)) = (segments(&limb), labels.joints.get(&limb).filter(|j| j.len() >= 3)) else {
            symbol(app, layer, &limb, labels.joints.get(&limb).and_then(|j| j.first().copied()));
            symbols.push(layer);
            continue;
        };
        let locked = lock_all_but(app, layer);
        let (a, b, c) = (j[0], j[1], j[2]);
        // Down the limb's main direction: a hanging arm is cut across y, a wing across x.
        let vertical = (c[1] - a[1]).abs() >= (c[0] - a[0]).abs();
        let axis = usize::from(vertical);
        let ahead = if c[axis] >= a[axis] { 1.0e6 } else { -1.0e6 };
        let rect = |from: f32, to: f32| {
            let (lo, hi) = (from.min(to), from.max(to));
            if vertical { json!({"x0": -1.0e6, "y0": lo, "x1": 1.0e6, "y1": hi}) } else { json!({"x0": lo, "y0": -1.0e6, "x1": hi, "y1": 1.0e6}) }
        };
        for (name, area, pivot) in [(names[2], rect(c[axis], ahead), c), (names[1], rect(b[axis], c[axis]), b)] {
            let piece = format!("{limb}_{name}");
            let cut = (|| -> Result<(), String> {
                cmd(app, "layer.select", json!({"layer": layer}))?;
                cmd(app, "edit.deselect", json!({}))?;
                cmd(app, "raw.select_rect", area)?;
                cmd(app, "edit.cut", json!({}))?;
                cmd(app, "layer.new", json!({"name": piece}))?;
                cmd(app, "edit.paste_in_place", json!({}))?;
                Ok(())
            })();
            if cut.is_ok() {
                let l = layer_now(app);
                symbol(app, l, &piece, Some(pivot));
                let _ = cmd(app, "layer.set_properties", json!({"layer": l, "locked": true}));
                symbols.push(l);
                made.push((piece, l));
            }
        }
        unlock(app, &locked);
        let upper = format!("{limb}_{}", names[0]);
        let _ = cmd(app, "layer.rename", json!({"layer": layer, "name": upper}));
        symbol(app, layer, &upper, Some(a));
        symbols.push(layer);
        if let Some(m) = made.iter_mut().find(|(_, l)| *l == layer) {
            m.0 = upper;
        }
    }
    for (_, l) in &made {
        let _ = cmd(app, "layer.set_properties", json!({"layer": l, "locked": false}));
    }
    // 4. The other parts as symbols (the head's parts turn about the neck).
    let neck = labels.joints.get("neck").and_then(|j| j.first().copied());
    for (name, l) in made.clone() {
        if !symbols.contains(&l) {
            symbol(app, l, &name, neck);
        }
    }
    if made.is_empty() {
        app.s.end_gesture();
        return Err(tr!("no part could be moved to its layer: {list}", list = problems.join("; ")));
    }
    // 5. The traced layer: gone when every shape found a part, else kept as "other".
    let rest = app.s.elements_on(anicraft_doc::LayerId(source)).len();
    if rest == 0 {
        let _ = cmd(app, "layer.delete", json!({"layer": source}));
    } else {
        // i18n-exempt: a layer name
        let _ = cmd(app, "layer.rename", json!({"layer": source, "name": "other"}));
        made.push(("other".into(), source));
    }
    // 6. Fit the character on the stage, centred, about 85% of its height.
    fit(app, &made);
    let _ = cmd(app, "edit.deselect", json!({}));
    app.s.end_gesture();
    let names: Vec<&str> = made.iter().map(|(n, _)| n.as_str()).collect();
    let mut text = tr!(
        "I traced your picture and put the character on {count} layers: {names}. Each limb is in three parts that turn at its joints, and the whole build is one Ctrl+Z.",
        count = made.len(),
        names = names.join(", ")
    )
    .to_string();
    if !problems.is_empty() {
        text.push_str(&format!("\n\n{}", tr!("Some parts couldn't be moved: {list}", list = problems.join("; "))));
    }
    Ok(text)
}

/// A layer's artwork as a symbol named `name`, turning about `pivot`.
fn symbol(app: &mut App, layer: u64, name: &str, pivot: Option<[f32; 2]>) {
    if cmd(app, "layer.select", json!({"layer": layer, "select": true})).is_err() {
        return;
    }
    if cmd(app, "modify.convert_to_symbol", json!({"name": name})).is_ok()
        && let Some(p) = pivot
    {
        let _ = cmd(app, "modify.transformation_point", json!({"x": p[0], "y": p[1]}));
    }
}

/// Locks every unlocked layer but `keep`; returns those it locked.
fn lock_all_but(app: &mut App, keep: u64) -> Vec<u64> {
    let open: Vec<u64> = app.s.timeline().layers.iter().filter(|l| l.id.0 != keep && !l.locked).map(|l| l.id.0).collect();
    for l in &open {
        let _ = cmd(app, "layer.set_properties", json!({"layer": l, "locked": true}));
    }
    open
}

fn unlock(app: &mut App, layers: &[u64]) {
    for l in layers {
        let _ = cmd(app, "layer.set_properties", json!({"layer": l, "locked": false}));
    }
}

/// The bounds of everything on `layer`.
fn layer_bounds(app: &App, layer: u64) -> anicraft_geom::Rect {
    let l = anicraft_doc::LayerId(layer);
    app.s.elements_on(l).iter().fold(anicraft_geom::Rect::EMPTY, |r, e| r.union(&app.s.element_bounds_on(l, e.id)))
}

/// Scales and centres the built layers' artwork on the stage.
fn fit(app: &mut App, made: &[(String, u64)]) {
    let mut bounds = anicraft_geom::Rect::EMPTY;
    let mut picks: Vec<(u64, Vec<u64>)> = Vec::new();
    for (_, l) in made {
        let layer = anicraft_doc::LayerId(*l);
        let ids: Vec<u64> = app.s.elements_on(layer).iter().map(|e| e.id.0).collect();
        for id in &ids {
            bounds = bounds.union(&app.s.element_bounds_on(layer, anicraft_doc::ElementId(*id)));
        }
        picks.push((*l, ids));
    }
    if bounds.is_empty() {
        return;
    }
    let info = app.s.info();
    let (sw, sh) = (info["stage"]["width"].as_f64().unwrap_or(1280.0) as f32, info["stage"]["height"].as_f64().unwrap_or(720.0) as f32);
    let s = (0.85 * sh / bounds.height()).min(0.9 * sw / bounds.width());
    let c = bounds.center();
    let _ = cmd(app, "edit.deselect", json!({}));
    for (l, ids) in picks {
        if !ids.is_empty() {
            let _ = cmd(app, "element.select", json!({"ids": ids, "layer": l, "add": true}));
        }
    }
    let _ = cmd(app, "modify.transform", json!({"a": s, "b": 0, "c": 0, "d": s, "e": sw / 2.0 - s * c.x, "f": sh / 2.0 - s * c.y}));
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A picture with a request to draw it is for this; a question, a warp, or no picture isn't.
    #[test]
    fn a_picture_to_draw_is_built_on_layers() {
        assert!(wanted("draw this", true));
        assert!(wanted("Create this character and animate it walking", true));
        assert!(!wanted("draw this", false));
        assert!(!wanted("what colour is his shirt?", true));
        assert!(!wanted("animate it with a warp mesh", true));
        assert!(wants_motion("create this and animate it walking") && !wants_motion("draw this"));
    }

    /// The answer's labels and joints are read; unknown part names become "other".
    #[test]
    fn labels_and_joints_are_read_from_the_answer() {
        let a = "Here: {\"kind\": \"person\", \"parts\": {\"4\": \"hair\", \"5\": \"Face\", \"6\": \"cape\"}, \"joints\": {\"arm_l\": [[1,2],[3,4],[5,6]], \"neck\": [7,8]}}";
        let l = parse_labels(a).unwrap();
        assert_eq!(l.kind, "person");
        assert_eq!(l.parts, vec![(4, "hair".into()), (5, "face".into()), (6, "other".into())]);
        assert_eq!(l.joints["arm_l"], vec![[1.0, 2.0], [3.0, 4.0], [5.0, 6.0]]);
        assert_eq!(l.joints["neck"], vec![[7.0, 8.0]]);
        assert!(parse_labels("no json here").is_err());
    }

    /// The request lists every shape compactly and names the parts and the answer's form.
    #[test]
    fn the_label_request_is_short_and_complete() {
        let shapes = vec![Shape { id: 7, colour: "#8f3f1f".into(), bounds: [10.0, 20.0, 30.0, 40.0] }];
        let p = label_prompt("boy.png", (100, 200), &shapes);
        assert!(p.contains("7 #8f3f1f 10,20,30,40") && p.contains("boy.png (100x200 px)"));
        assert!(p.contains("eyebrow_l") && p.contains("lower_body") && p.contains("\"joints\""));
        assert!(p.len() < 3_000, "short: {}", p.len());
    }

    /// The whole build on a drawn test figure: traced, labelled by colour (standing in for the
    /// AI), and built: each part on its own layer, the shorts split between the legs, every limb
    /// in three, nothing left on the traced layer, and all of it one undo step.
    #[test]
    fn a_traced_figure_is_built_on_named_layers() {
        // A 400x600 figure on white: skin face with two dark eyes, an orange shirt, teal shorts
        // across both legs, skin arms beside the shirt and skin legs below the shorts.
        let (w, h) = (400u32, 600u32);
        let mut rgba = vec![255u8; (w * h * 4) as usize];
        let mut fill = |x0: u32, y0: u32, x1: u32, y1: u32, c: [u8; 3]| {
            for y in y0..y1 {
                for x in x0..x1 {
                    let i = ((y * w + x) * 4) as usize;
                    rgba[i..i + 3].copy_from_slice(&c);
                }
            }
        };
        let (skin, dark, orange, teal) = ([250, 190, 150], [40, 30, 30], [250, 100, 30], [40, 110, 115]);
        fill(150, 20, 250, 130, skin); // face
        fill(170, 60, 190, 80, dark); // eye_l
        fill(210, 60, 230, 80, dark); // eye_r
        fill(140, 140, 260, 300, orange); // torso
        fill(100, 140, 130, 380, skin); // arm_l
        fill(270, 140, 300, 380, skin); // arm_r
        fill(140, 300, 260, 360, teal); // shorts
        fill(150, 360, 190, 560, skin); // leg_l
        fill(210, 360, 250, 560, skin); // leg_r
        let png = anicraft_doc::encode_png(w, h, &rgba).unwrap();
        let picture = Picture { name: "figure.png".into(), mime: "image/png".into(), data: anicraft_doc::base64_encode(&png) };

        let dir = std::env::temp_dir().join(format!("anicraft-character-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let ctx = egui::Context::default();
        let mut app = App::with_context(&ctx, anicraft_engine::Session::new(anicraft_doc::Document::default()), None);
        app.s.path = Some(dir.join("figure.anicraft"));

        // A plain background: cleared and cropped to the figure (x 100..300, y 20..560) with a
        // 4 px margin, so the traced shapes sit 96, 16 px further up-left than drawn.
        let png = prepare(&picture).unwrap().expect("a plain background is cleared");
        let (source, size, shapes) = trace_png(&mut app, &png).unwrap();
        assert_eq!(size, (208, 548));
        let (dx, dy) = (96.0, 16.0);
        // The AI's part: label each traced shape (here by its colour and place).
        let part = |s: &Shape| -> &str {
            let [x0, y0, x1, _] = s.bounds;
            let (x0, y0, x1) = (x0 + dx, y0 + dy, x1 + dx);
            let left = (x0 + x1) / 2.0 < 200.0;
            let c = u32::from_str_radix(s.colour.trim_start_matches('#'), 16).unwrap_or(0);
            let (r, g, b) = ((c >> 16) & 255, (c >> 8) & 255, c & 255);
            if r + g + b < 250 {
                if left { "eye_l" } else { "eye_r" }
            } else if r > 200 && g < 150 && b < 90 {
                "torso"
            } else if r < 100 && g > 80 {
                "lower_body"
            } else if y0 < 140.0 {
                "face"
            } else if y0 >= 300.0 {
                if left { "leg_l" } else { "leg_r" }
            } else if left {
                "arm_l"
            } else {
                "arm_r"
            }
        };
        let mut labels = Labels { kind: "person".into(), ..Labels::default() };
        labels.parts = shapes.iter().map(|s| (s.id, part(s).to_string())).collect();
        for (limb, j) in [("arm_l", [[115.0, 145.0], [115.0, 260.0], [115.0, 340.0]]), ("arm_r", [[285.0, 145.0], [285.0, 260.0], [285.0, 340.0]]), ("leg_l", [[170.0, 300.0], [170.0, 440.0], [170.0, 520.0]]), ("leg_r", [[230.0, 300.0], [230.0, 440.0], [230.0, 520.0]])] {
            labels.joints.insert(limb.into(), j.iter().map(|p| [p[0] - dx, p[1] - dy]).collect());
        }
        let undo_before = app.s.history_len();
        let text = build(&mut app, source, &labels).unwrap();

        let names: Vec<String> = app.s.timeline().layers.iter().map(|l| l.name.clone()).collect();
        for want in ["face", "eye_l", "eye_r", "torso", "arm_l_upper", "arm_l_lower", "arm_l_hand", "arm_r_hand", "leg_l_upper", "leg_l_lower", "leg_l_foot", "leg_r_foot"] {
            assert!(names.iter().any(|n| n == want), "{want} in {names:?} ({text})");
        }
        assert!(!names.iter().any(|n| n == "lower_body" || n == "Source" || n == "other"), "shorts split, nothing left over: {names:?}
{text}");
        // Each leg's upper part has its half of the shorts: taller than the lower part.
        let tall = |name: &str| {
            let l = app.s.timeline().layers.iter().find(|l| l.name == name).unwrap().id;
            layer_bounds(&app, l.0).height()
        };
        for leg in ["leg_l", "leg_r"] {
            assert!(tall(&format!("{leg}_upper")) > 1.4 * tall(&format!("{leg}_lower")), "{leg}'s upper part has its shorts");
        }
        assert_eq!(app.s.history_len(), undo_before + 1, "one undo step");
        let _ = std::fs::remove_dir_all(dir);
    }

    /// Shapes the AI calls background are kept as that label (and removed by the build).
    #[test]
    fn background_shapes_are_labelled_for_removal() {
        let l = parse_labels("{\"parts\": {\"1\": \"background\", \"2\": \"hair\"}}").unwrap();
        assert_eq!(l.parts, vec![(1, "background".into()), (2, "hair".into())]);
    }

    /// A box answer crops the picture to it; a missing or tiny box is refused.
    #[test]
    fn the_characters_box_crops_the_picture() {
        let png = anicraft_doc::encode_png(100, 80, &[200; 100 * 80 * 4]).unwrap();
        let picture = Picture { name: "p.png".into(), mime: "image/png".into(), data: anicraft_doc::base64_encode(&png) };
        let cut = crop_to_answer(&picture, "{\"box\": [10, 5, 60, 45]}").unwrap();
        let px = anicraft_doc::decode_png(&cut).unwrap();
        assert_eq!((px.width, px.height), (50, 40));
        assert!(crop_to_answer(&picture, "no box").is_err());
        assert!(crop_to_answer(&picture, "{\"box\": [10, 5, 12, 6]}").is_err());
    }

    /// Limbs split in three with the right names; the head's parts don't.
    #[test]
    fn limbs_have_three_segments() {
        assert_eq!(segments("arm_l"), Some(["upper", "lower", "hand"]));
        assert_eq!(segments("leg_fr"), Some(["upper", "lower", "foot"]));
        assert_eq!(segments("wing_r"), Some(["upper", "lower", "tip"]));
        assert_eq!(segments("tail"), Some(["base", "mid", "tip"]));
        assert_eq!(segments("hair"), None);
    }
}
