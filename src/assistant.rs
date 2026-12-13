//! Commands › AI Assistant (Ctrl+Alt+I): a chat panel where you ask an AI service, in your own
//! words, to draw, animate or change the open document. It is a dock panel
//! (`dock::Panel::Assistant`): it docks, tabs and floats like the others, and a round button on
//! the stage opens it.
//!
//! You pick a service (OpenAI, Claude, Gemini, NVIDIA, OpenRouter, Groq, Ollama on this
//! computer, or any OpenAI-compatible address), save its key, which goes to the system's
//! credential store (`assistant_keys`), and pick one of the models the service lists. The model
//! gets the same five tools as `anicraft-cli mcp` and they run here, on this window's document,
//! through `remote::Live`: every edit is an ordinary command, one undo step, held back while you
//! are dragging. Its commands read and write files only in the document's folder (or the
//! settings folder's `Assistant files` for an unsaved document), as an automation root (ADR 0124).
//!
//! Requests run on a thread of their own; the tools run at the start of a frame.

use crate::a11y::Named;
use crate::app::App;
use crate::assistant_keys::{self as keys, Settings};
use crate::assistant_net::{self as net, Call, Picture, Reply, Service, ToolOut, Turn, Usage};
use crate::dock::Panel;
use crate::icons::Icon;
use crate::theme::{T, Type, text};
use crate::timeline::icon_button;
use serde::{Deserialize, Serialize};
use anicraft_engine::access::Roots;
use anicraft_engine::assistant::{PROVIDERS, Protocol, Provider, provider};
use egui::{Button, Id, Key, Modifiers, TextEdit, vec2};
use serde_json::Value;
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, TryRecvError, channel};

/// Most model turns for one message, so a model that keeps calling tools stops.
const MAX_ROUNDS: usize = 40;

// i18n-exempt: read by the model, not shown.
const SYSTEM: &str = "You are the assistant inside AniCraft, a 2D animation studio. The person \
talks to you in a chat window beside the stage and sees every change you make at once. Every edit \
is a command: call anicraft_commands to find one (filter by words such as 'rect', 'tween', \
'keyframe' or 'export'), then anicraft_run with its id and params, or anicraft_run_script for \
several in order. Read params summaries carefully. Frames in params are 0-based. Commands act on \
the current scene, layer, frame and selection, which anicraft_document reports: look at it before \
editing. Use anicraft_render to check a frame when you can see pictures. Every edit can be undone \
with edit.undo. Commands that would lose work or replace a file refuse until params include \
\"confirm\": true: ask the person in the chat before confirming. Files can be read and written only \
in the folder the person's document is in. Keep answers short and say what you did.";

/// The window's state.
#[derive(Default)]
pub struct Assistant {
    settings: Settings,
    /// The settings section is open (`None`: open by itself until a key is saved).
    show_settings: Option<bool>,
    /// The earlier chats are listed in place of the conversation.
    show_history: bool,
    /// The AI extensions (install, sign in, open) are listed in place of the conversation.
    show_extensions: bool,
    /// Undo was pressed under the last answer (run on the document after drawing).
    undo_now: bool,
    /// The earlier chats, newest first: (file name without `.json`, title).
    history: Vec<(String, String)>,
    /// This chat's file name in the chats folder, once it has been saved.
    chat_id: Option<String>,
    /// The conversation changed since it was saved.
    unsaved: bool,
    /// Pictures attached to the next message.
    attached: Vec<Picture>,
    /// An image file being picked, and where it comes.
    picking: Option<Receiver<Option<Result<Picture, String>>>>,
    /// When the exchange under way started (the timer beside "Thinking…").
    started: Option<std::time::Instant>,
    /// Stops the app (Claude Code, Codex, Gemini CLI) answering now.
    cancel: Option<Arc<std::sync::atomic::AtomicBool>>,
    /// Live logs streamed from the running assistant (tool calls, progress steps).
    pub live_log: Arc<std::sync::Mutex<Vec<String>>>,
    /// Each app's installed and newest versions, once looked up (by service id).
    versions: std::collections::HashMap<String, AppVersions>,
    /// An app's versions being looked up.
    version_job: Option<(String, Receiver<AppVersions>)>,
    /// An app being installed or updated: (service id, where the result comes).
    app_job: Option<(String, Receiver<Result<(), String>>)>,
    loaded: bool,
    /// A key being typed (never shown, cleared once saved).
    key_field: String,
    /// Show the key field's text instead of dots.
    show_key: bool,
    /// Whether the picked service has a key saved (`None`: not looked yet).
    has_key: Option<bool>,
    /// The picked service's models, once fetched.
    models: Vec<String>,
    /// Whether each model (`service|model`) answered a test chat with the tools: `Err` holds
    /// why it can't be used here.
    checks: std::collections::HashMap<String, Result<(), String>>,
    /// The model being checked, and where its answer comes.
    checking: Option<(String, Receiver<Result<(), String>>)>,
    /// The list was asked for since this service was picked (once, by itself, when the window
    /// shows with a key ready).
    asked_models: bool,
    fetching: Option<Receiver<Result<Vec<String>, String>>>,
    turns: Vec<Turn>,
    input: String,
    waiting: Option<Receiver<Result<Reply, String>>>,
    /// Calls the model asked for that haven't run yet, and the answers so far.
    queue: VecDeque<Call>,
    outs: Vec<ToolOut>,
    rounds: usize,
    /// How many times an app was shown the frame for this message, and the frame to show it next.
    looks: usize,
    look: Option<Picture>,
    /// Where file.import may read (the document's folder): the attached pictures go there too.
    files_dir: Option<PathBuf>,
    /// The service of the exchange under way.
    service: Option<Service>,
    /// A character being built from a picture on layers (assistant_character).
    character: Option<crate::assistant_character::Job>,
    /// The last thing to tell the person, and whether it is a problem.
    notice: Option<(String, bool)>,
}

/// The chats: one tab each, with its own service, model and conversation, all of them running
/// whichever one is shown.
#[derive(Default)]
pub struct Assistants {
    tabs: Vec<Assistant>,
    current: usize,
}

/// Most chats open at once: one for each service, each switched to by its icon.
const MAX_TABS: usize = PROVIDERS.len();

impl Assistants {
    /// The chat shown (there is always one).
    fn cur(&mut self) -> &mut Assistant {
        if self.tabs.is_empty() {
            let mut first = Assistant::default();
            first.load();
            self.tabs.push(first);
        }
        self.current = self.current.min(self.tabs.len() - 1);
        &mut self.tabs[self.current]
    }

    fn any_busy(&self) -> bool {
        self.tabs.iter().any(Assistant::busy)
    }

    /// Opens another chat with `service`, and shows it.
    fn open_tab(&mut self, service: &str) {
        if self.tabs.len() >= MAX_TABS {
            return;
        }
        let mut chat = Assistant::default();
        chat.load();
        if provider(service).is_some() {
            chat.settings.provider = service.to_string();
        }
        self.tabs.push(chat);
        self.current = self.tabs.len() - 1;
    }
}

impl Assistant {
    fn prov(&self) -> &'static Provider {
        provider(&self.settings.provider).unwrap_or(&PROVIDERS[0])
    }

    /// Reads `assistant.json` the first time it is needed.
    fn load(&mut self) {
        if self.loaded {
            return;
        }
        self.settings = Settings::load();
        if provider(&self.settings.provider).is_none() {
            self.settings.provider = PROVIDERS[0].id.to_string();
        }
        self.loaded = true;
    }

    fn busy(&self) -> bool {
        self.waiting.is_some() || !self.queue.is_empty() || !self.outs.is_empty() || self.character.is_some()
    }

    fn base_url(&self) -> String {
        let p = self.prov();
        let url = if p.id == "custom" { self.settings.custom_url.trim() } else { p.base_url };
        url.trim_end_matches('/').to_string()
    }

    fn model(&self) -> String {
        self.settings.models.get(self.prov().id).cloned().unwrap_or_default()
    }

    fn save_settings(&mut self) {
        if let Err(e) = self.settings.save() {
            self.notice = Some((tr!("Your choices couldn't be saved: {reason}", reason = e), true));
        }
    }

    /// Where requests go, with the key from the credential store.
    fn service(&self, need_model: bool) -> Result<Service, String> {
        let p = self.prov();
        let base_url = self.base_url();
        if base_url.is_empty() {
            return Err(tr!("Type the service's address first, e.g. http://localhost:1234/v1").into());
        }
        let key = if p.needs_key || p.id == "custom" { keys::load(p.id).map_err(|e| tr!("Your key couldn't be read from {store}: {reason}", store = keys::where_kept(p.id), reason = e))? } else { None };
        // An "Other" service may be a local server that takes no key.
        if key.is_none() && p.needs_key && p.id != "custom" {
            return Err(tr!("Save a key for {service} first.", service = p.name));
        }
        let model = self.model();
        if need_model && model.trim().is_empty() {
            return Err(tr!("Pick a model first.").into());
        }
        Ok(Service { protocol: p.protocol, base_url, key, model: model.trim().to_string(), pictures: p.pictures })
    }

    /// Asks the service for its models (shown in the model list when they come).
    fn fetch_models(&mut self, ctx: &egui::Context) {
        // An app on this computer: the list it gives (Antigravity asks its service, in the
        // background), else its own short one.
        if self.prov().protocol == Protocol::App {
            let id = self.prov().id;
            self.asked_models = true;
            let prefix = format!("{id}|");
            self.checks.retain(|k, _| !k.starts_with(&prefix));
            if id == "antigravity" && crate::assistant_cli::find(self.prov().base_url).is_some() {
                let (tx, rx) = channel();
                let ctx = ctx.clone();
                std::thread::spawn(move || {
                    let _ = tx.send(crate::assistant_cli::app_models(id));
                    ctx.request_repaint();
                });
                self.fetching = Some(rx);
            } else {
                self.models = crate::assistant_cli::info(id).models.iter().map(|m| m.to_string()).collect();
            }
            return;
        }
        let svc = match self.service(false) {
            Ok(s) => s,
            Err(e) => {
                self.notice = Some((e, true));
                return;
            }
        };
        let (tx, rx) = channel();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let _ = tx.send(net::list_models(&svc));
            ctx.request_repaint();
        });
        self.fetching = Some(rx);
        self.asked_models = true;
        // A fresh list is a fresh start: models are checked again (a key may have changed).
        let prefix = format!("{}|", self.prov().id);
        self.checks.retain(|k, _| !k.starts_with(&prefix));
        self.notice = Some((tr!("Fetching models…").into(), false));
    }

    fn check_key(&self) -> String {
        format!("{}|{}", self.prov().id, self.model().trim())
    }

    /// What the check said about the picked model (`None`: not checked yet).
    fn check(&self) -> Option<&Result<(), String>> {
        self.checks.get(&self.check_key())
    }

    /// Sends the picked model one tiny chat with the tools, once, to see that it can be used.
    fn start_check(&mut self, ctx: &egui::Context) {
        let key = self.check_key();
        if self.checking.is_some() || self.checks.contains_key(&key) || self.model().trim().is_empty() {
            return;
        }
        // An app is ready when it is installed (signing in is checked by its first answer).
        if self.prov().protocol == Protocol::App {
            let found = crate::assistant_cli::find(self.prov().base_url).map(|_| ()).ok_or_else(|| tr!("{app} isn't installed on this computer", app = self.prov().base_url));
            self.checks.insert(key, found);
            return;
        }
        let Ok(svc) = self.service(true) else { return };
        let tools = anicraft_cli::mcp::tools();
        let (tx, rx) = channel();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let _ = tx.send(net::check_model(&svc, &tools));
            ctx.request_repaint();
        });
        self.checking = Some((key, rx));
    }

    /// A new service was picked: forget the last one's list, and fetch this one's.
    fn changed_service(&mut self, ctx: &egui::Context) {
        self.has_key = None;
        self.key_field.clear();
        self.models.clear();
        self.fetching = None;
        self.asked_models = false;
        self.notice = None;
        self.save_settings();
        let p = self.prov();
        let ready = !p.needs_key || matches!(keys::load(p.id), Ok(Some(_)));
        if ready && !self.base_url().is_empty() {
            self.fetch_models(ctx);
        }
    }

    /// Sends the conversation as it is now.
    /// `state`: the document now, for an app's follow-up after its steps ran (an app reads
    /// the document from its message; a service with tools reads it itself).
    fn request(&mut self, ctx: &egui::Context, state: Option<String>) {
        let Some(svc) = self.service.clone() else { return };
        if svc.protocol == Protocol::App {
            self.request_app(ctx, svc, state);
            return;
        }
        let turns = self.turns.clone();
        let tools = anicraft_cli::mcp::tools();
        let (tx, rx) = channel();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let system = format!("{SYSTEM}

{}", crate::assistant_cli::DRAWING);
            let _ = tx.send(net::chat(&svc, &system, &turns, &tools));
            ctx.request_repaint();
        });
        self.waiting = Some(rx);
    }

    fn send(&mut self, ctx: &egui::Context, context: String) {
        let message = self.input.trim().to_string();
        if message.is_empty() || self.busy() {
            return;
        }
        if self.prov().protocol == Protocol::App && crate::assistant_cli::signed_in(self.prov().id) == crate::assistant_cli::SignIn::No {
            self.notice = Some((tr!("Sign in to {app} first: press Sign in above the message box.", app = crate::i18n::t(self.prov().short)), true));
            return;
        }
        if !self.attached.is_empty() && !self.prov().pictures && self.prov().protocol != Protocol::App {
            self.notice = Some((tr!("{service} is sent text only here: remove the pictures, or pick a service that sees them (OpenAI, Claude, Gemini, OpenRouter).", service = self.prov().name), true));
            return;
        }
        if let Some(Err(_)) = self.check() {
            self.notice = Some((tr!("This model can't be used here. Pick another model first.").into(), true));
            return;
        }
        match self.service(true) {
            Ok(s) => self.service = Some(s),
            Err(e) => {
                self.notice = Some((e, true));
                return;
            }
        }
        self.turns.push(Turn::User { text: message, context, pictures: std::mem::take(&mut self.attached) });
        self.unsaved = true;
        self.show_history = false;
        self.started = Some(std::time::Instant::now());
        if let Ok(mut l) = self.live_log.lock() {
            l.clear();
        }
        self.input.clear();
        self.rounds = 0;
        self.looks = 0;
        self.look = None;
        self.notice = None;
        // A picture to draw: AniCraft traces it and builds the layers, the AI only labels.
        if let Some(Turn::User { text, pictures, .. }) = self.turns.last()
            && let (Some(picture), Some(service)) = (pictures.first(), self.service.clone())
            && crate::assistant_character::wanted(text, true)
        {
            let cancel = Arc::new(std::sync::atomic::AtomicBool::new(false));
            self.cancel = Some(cancel.clone());
            self.character = Some(crate::assistant_character::Job::new(text.clone(), picture.clone(), service, self.prov().id, cancel, self.live_log.clone()));
            ctx.request_repaint();
            return;
        }
        self.request(ctx, None);
    }

    /// Runs the app once on the conversation, on a thread of its own.
    fn request_app(&mut self, ctx: &egui::Context, svc: Service, state: Option<String>) {
        let id = self.prov().id;
        let Some(program) = crate::assistant_cli::find(&svc.base_url) else {
            self.turns.push(Turn::Note(tr!("{app} isn't installed on this computer: see the settings.", app = svc.base_url)));
            self.service = None;
            return;
        };
        // The document as sent with the last message, unless a newer state is given.
        let state = state.or_else(|| self.turns.iter().rev().find_map(|t| if let Turn::User { context, .. } = t { Some(context.clone()) } else { None })).unwrap_or_default();
        // The pictures attached to the last message, as files the app can look at.
        let pictures = latest_pictures(&self.turns);
        let images = crate::assistant_cli::picture_files(&pictures);
        let imports = crate::assistant_cli::import_copies(&pictures, self.files_dir.as_deref());
        let message = self.turns.iter().rev().find_map(|t| if let Turn::User { text, .. } = t { Some(text.clone()) } else { None }).unwrap_or_default();
        let deep = crate::assistant_cli::wants_drawing(&message, !pictures.is_empty());
        // After a drawing's steps ran: the frame as it looks now, to check it.
        // i18n-exempt: a file's name on disk
        let look = self.look.take().and_then(|pic| crate::assistant_cli::save_picture(&pic, "frame-now.png"));
        let prompt = crate::assistant_cli::prompt(&state, &self.turns, &images, &imports, look.as_deref());
        let images: Vec<PathBuf> = images.into_iter().chain(look).collect();
        let cancel = Arc::new(std::sync::atomic::AtomicBool::new(false));
        self.cancel = Some(cancel.clone());
        let round = self.rounds;
        let (tx, rx) = channel();
        let ctx = ctx.clone();
        let log_sink = self.live_log.clone();
        let ctx_sink = ctx.clone();
        std::thread::spawn(move || {
            let answer = crate::assistant_cli::run(id, &program, &svc.model, prompt, &images, deep, cancel, Some(log_sink), Some(ctx_sink)).map(|(a, usage)| crate::assistant_cli::reply(&a, round, usage));
            let _ = tx.send(answer);
            ctx.request_repaint();
        });
        self.waiting = Some(rx);
    }

    /// Stops the exchange: calls not yet run are answered as stopped, so the conversation stays
    /// one the service accepts next time.
    fn stop(&mut self) {
        if let Some(c) = self.cancel.take() {
            c.store(true, std::sync::atomic::Ordering::Relaxed);
        }
        if let Ok(mut l) = self.live_log.lock() {
            l.clear();
        }
        self.waiting = None;
        let stopped: Vec<ToolOut> = self.queue.drain(..).map(|c| ToolOut {
                call_id: c.id,
                // i18n-exempt: read by the model, not shown
                text: "stopped by the person".into(),
                is_error: true,
                png: None,
            }).collect();
        self.outs.extend(stopped);
        if !self.outs.is_empty() {
            self.turns.push(Turn::Results(std::mem::take(&mut self.outs)));
        }
        self.service = None;
        self.character = None;
        self.notice = Some((tr!("Stopped.").into(), false));
    }
}

/// A chat as it is kept in the chats folder (pictures' bytes are left out).
#[derive(Serialize, Deserialize)]
struct SavedChat {
    title: String,
    turns: Vec<Turn>,
}

/// Where chats are kept: the settings folder's `Assistant chats`, one JSON file each.
fn chats_dir() -> Option<PathBuf> {
    // Tests never read or write the person's chats.
    if cfg!(test) {
        return None;
    }
    // i18n-exempt: a folder's name on disk, the same in every language
    crate::platform::config_dir().map(|d| d.join("Assistant chats"))
}

/// A chat's file name: when it started, in milliseconds, so names sort by age.
fn new_chat_id() -> String {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis()).to_string()
}

/// Its title: the start of the first message.
fn chat_title(turns: &[Turn]) -> Option<String> {
    turns.iter().find_map(|t| match t {
        Turn::User { text, .. } => {
            let line = text.lines().next().unwrap_or("").trim();
            Some(if line.chars().count() > 48 { format!("{}…", line.chars().take(48).collect::<String>()) } else { line.to_string() })
        }
        _ => None,
    })
}

impl Assistant {
    /// Keeps the conversation in the chats folder (a failure is said, and the chat stays open).
    fn save_chat(&mut self) {
        self.unsaved = false;
        let (Some(dir), Some(title)) = (chats_dir(), chat_title(&self.turns)) else { return };
        let id = self.chat_id.get_or_insert_with(new_chat_id).clone();
        let saved = SavedChat { title, turns: self.turns.clone() };
        let written = std::fs::create_dir_all(&dir)
            .map_err(|e| e.to_string())
            .and_then(|()| serde_json::to_vec(&saved).map_err(|e| e.to_string()))
            .and_then(|bytes| crate::platform::write_private_file(&dir.join(format!("{id}.json")), &bytes).map_err(|e| e.to_string()));
        if let Err(e) = written {
            self.notice = Some((tr!("This chat couldn't be kept in your history: {reason}", reason = e), true));
        }
    }

    /// Reads the list of earlier chats, newest first.
    fn refresh_history(&mut self) {
        let mut list: Vec<(u128, String, String)> = chats_dir()
            .and_then(|d| std::fs::read_dir(d).ok())
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|e| {
                let path = e.path();
                let id = path.file_stem()?.to_str()?.to_string();
                let order = id.parse::<u128>().ok()?;
                let saved: SavedChat = serde_json::from_slice(&std::fs::read(&path).ok()?).ok()?;
                Some((order, id, saved.title))
            })
            .collect();
        list.sort_by_key(|c| std::cmp::Reverse(c.0));
        list.truncate(200);
        self.history = list.into_iter().map(|(_, id, title)| (id, title)).collect();
    }

    fn open_chat(&mut self, id: &str) {
        let read = chats_dir()
            .ok_or_else(String::new)
            .and_then(|d| std::fs::read(d.join(format!("{id}.json"))).map_err(|e| e.to_string()))
            .and_then(|b| serde_json::from_slice::<SavedChat>(&b).map_err(|e| e.to_string()));
        match read {
            Ok(saved) => {
                self.turns = saved.turns;
                self.chat_id = Some(id.to_string());
                self.unsaved = false;
                self.show_history = false;
                self.notice = None;
            }
            Err(e) => self.notice = Some((tr!("That chat couldn't be opened: {reason}", reason = e), true)),
        }
    }

    fn delete_chat(&mut self, id: &str) {
        if let Some(d) = chats_dir() {
            let _ = std::fs::remove_file(d.join(format!("{id}.json")));
        }
        if self.chat_id.as_deref() == Some(id) {
            self.chat_id = None;
            self.turns.clear();
        }
        self.refresh_history();
    }

    /// Starts a new chat; the one open is already kept.
    fn new_chat(&mut self) {
        if self.unsaved {
            self.save_chat();
        }
        self.turns.clear();
        self.chat_id = None;
        self.attached.clear();
        self.input.clear();
        self.notice = None;
        self.show_history = false;
    }

    /// Asks for an image file on a thread of its own (the dialog doesn't hold up the window).
    fn pick_image(&mut self, ctx: &egui::Context) {
        // Tests click every control: no file dialog opens.
        if self.picking.is_some() || cfg!(test) {
            return;
        }
        let (tx, rx) = channel();
        let ctx = ctx.clone();
        let title = tr!("Attach a picture");
        let filter = tr!("Pictures");
        std::thread::spawn(move || {
            let picked = rfd::FileDialog::new().set_title(title).add_filter(filter, &["png", "jpg", "jpeg", "webp", "gif"]).pick_file();
            let _ = tx.send(picked.map(|path| read_picture(&path)));
            ctx.request_repaint();
        });
        self.picking = Some(rx);
    }
}

/// Largest picture attached, in bytes (services refuse bigger ones).
const MAX_PICTURE_BYTES: u64 = 8 << 20;

/// A picture file, ready to send.
fn read_picture(path: &Path) -> Result<Picture, String> {
    let name = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
    let mime = match path.extension().map(|e| e.to_string_lossy().to_lowercase()).as_deref() {
        Some("png") => "image/png",
        Some("jpg" | "jpeg") => "image/jpeg",
        Some("webp") => "image/webp",
        Some("gif") => "image/gif",
        _ => return Err(tr!("{name} isn't a PNG, JPEG, WebP or GIF picture", name = name)),
    };
    let size = std::fs::metadata(path).map_err(|e| e.to_string())?.len();
    if size > MAX_PICTURE_BYTES {
        return Err(tr!("{name} is larger than 8 MB", name = name));
    }
    let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
    Ok(Picture { name, mime: mime.to_string(), data: anicraft_doc::base64_encode(&bytes) })
}

/// The current frame drawn as a PNG (as `anicraft_render` draws it), in base64.
fn frame_png(app: &mut App) -> Option<String> {
    let shot = anicraft_cli::mcp::call_tool(&mut crate::remote::Live(app), "anicraft_render", &serde_json::json!({}));
    shot.ok().and_then(|v| v.get("content").and_then(Value::as_array).and_then(|items| items.iter().find_map(|i| i.get("data").and_then(Value::as_str).map(str::to_string))))
}

/// The current frame as a picture to send.
fn attach_frame(app: &mut App) {
    let frame = app.s.frame;
    let data = frame_png(app);
    match data {
        Some(data) => app.assistant.cur().attached.push(Picture { name: tr!("Frame {number}", number = frame + 1), mime: "image/png".into(), data }),
        None => app.assistant.cur().notice = Some((tr!("The current frame couldn't be drawn.").into(), true)),
    }
}

/// What the AI is told about the document with each message: where the person is and what
/// they are working on, so "make this layer red" needs no explaining.
fn document_state(app: &App) -> String {
    let info = app.s.info();
    let layers = info.get("layers").and_then(Value::as_array).cloned().unwrap_or_default();
    let name = |l: &Value| l.get("name").and_then(Value::as_str).unwrap_or("?").to_string();
    let list: Vec<String> = layers
        .iter()
        .map(|l| {
            let mut n = format!("'{}'", name(l));
            if l.get("locked") == Some(&Value::Bool(true)) {
                // i18n-exempt: read by the model, not shown
                n.push_str(" (locked)");
            }
            if l.get("visible") == Some(&Value::Bool(false)) {
                // i18n-exempt: read by the model, not shown
                n.push_str(" (hidden)");
            }
            n
        })
        .collect();
    let current = layers.iter().find(|l| l.get("id") == info.get("layer")).map(name).unwrap_or_default();
    let scene = info.get("scene").and_then(Value::as_u64).unwrap_or(0);
    let scene_name = info.pointer(&format!("/scenes/{scene}/name")).and_then(Value::as_str).unwrap_or("?");
    let num = |p: &str| info.pointer(p).map(|v| v.to_string()).unwrap_or_default();
    let selected = info.get("selection").and_then(Value::as_array).map_or(0, Vec::len);
    let details = selection_details(app);
    let state = format!(
        // i18n-exempt: read by the model, not shown
        "[AniCraft, as this was sent: stage {}x{} at {} fps; scene '{scene_name}', {} frames; current frame {} (0-based); current layer '{current}'; layers, top first: {}; {selected} element(s) selected. Call anicraft_document for details.]",
        num("/stage/width"),
        num("/stage/height"),
        num("/stage/fps"),
        num("/frames"),
        num("/frame"),
        list.join(", ")
    );
    if details.is_empty() { state } else { format!("{state}\n{details}") }
}

/// An app's versions: what is installed (and from where) and the newest npm has.
#[derive(Clone, Debug, Default)]
pub struct AppVersions {
    installed: Option<String>,
    latest: Option<String>,
}

impl AppVersions {
    /// A newer version to update to, when one is known.
    fn update(&self) -> Option<(&str, &str)> {
        match (&self.installed, &self.latest) {
            (Some(a), Some(b)) if crate::assistant_cli::older(a, b) => Some((a, b)),
            _ => None,
        }
    }
}

impl Assistant {
    /// Looks up the chat's app's versions once (in the background): installed, and newest on npm.
    fn check_versions(&mut self, ctx: &egui::Context) {
        self.check_versions_for(self.prov().id, ctx);
    }

    /// [`check_versions`] for any app (one lookup at a time; the next starts when it is done).
    fn check_versions_for(&mut self, id: &str, ctx: &egui::Context) {
        let Some(p) = provider(id) else { return };
        if p.protocol != Protocol::App || self.version_job.is_some() || self.versions.contains_key(p.id) {
            return;
        }
        let (tx, rx) = channel();
        let ctx = ctx.clone();
        let (id, program) = (p.id, p.base_url);
        std::thread::spawn(move || {
            let found = crate::assistant_cli::locate(program);
            let installed = found.as_ref().and_then(|(path, _)| crate::assistant_cli::installed_version(path));
            let latest = crate::assistant_cli::latest_version(crate::assistant_cli::info(id).package).ok();
            let _ = tx.send(AppVersions { installed, latest });
            ctx.request_repaint();
        });
        self.version_job = Some((id.to_string(), rx));
    }

    /// Installs the chat's app, or updates it to the newest version, with AniCraft's own npm.
    fn install_app(&mut self, ctx: &egui::Context) {
        self.install_app_for(self.prov().id, ctx);
    }

    /// [`install_app`] for any app.
    fn install_app_for(&mut self, id: &'static str, ctx: &egui::Context) {
        if self.app_job.is_some() {
            return;
        }
        let name = provider(id).map_or(id, |p| p.base_url);
        let (tx, rx) = channel();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let _ = tx.send(crate::assistant_cli::install(id));
            ctx.request_repaint();
        });
        self.app_job = Some((id.to_string(), rx));
        self.notice = Some((tr!("Installing {app}… (this can take a minute or two)", app = name), false));
    }

    /// Takes in version lookups and installs.
    fn poll_app_jobs(&mut self) {
        if let Some((id, rx)) = &self.version_job {
            match rx.try_recv() {
                Ok(v) => {
                    self.versions.insert(id.clone(), v);
                    self.version_job = None;
                }
                Err(TryRecvError::Empty) => {}
                Err(TryRecvError::Disconnected) => self.version_job = None,
            }
        }
        if let Some((id, rx)) = &self.app_job {
            match rx.try_recv() {
                Ok(r) => {
                    let id = id.clone();
                    self.app_job = None;
                    // Looked up again: the new version, and whether the app is now there.
                    self.versions.remove(&id);
                    let prefix = format!("{id}|");
                    self.checks.retain(|k, _| !k.starts_with(&prefix));
                    let app = provider(&id).map_or("", |p| p.base_url);
                    self.notice = Some(match r {
                        Ok(()) => (tr!("{app} is installed and up to date. It is used from your next message: no need to restart AniCraft. Press Sign in if you haven't yet.", app = app), false),
                        Err(e) => (e, true),
                    });
                }
                Err(TryRecvError::Empty) => {}
                Err(TryRecvError::Disconnected) => self.app_job = None,
            }
        }
    }
}

/// The document for an app: the summary, then the document as `anicraft_document` describes it
/// (cut short past a size that would crowd out the conversation).
fn app_state(app: &App) -> String {
    const MAX_CHARS: usize = 6_000;
    let full = serde_json::to_string(&app.s.info()).unwrap_or_default();
    let full = if full.chars().count() > MAX_CHARS { format!("{}…", full.chars().take(MAX_CHARS).collect::<String>()) } else { full };
    format!("{}\n{full}", document_state(app))
}

/// What is selected, item by item: id, layer, what it is (a shape's fill and stroke, a text's
/// words, a symbol's name) and where it is, so "make this red" or "check it" needs no
/// explaining. Empty when nothing is selected.
fn selection_details(app: &App) -> String {
    use anicraft_engine::doc::{ElementKind, Paint};
    const MAX_ITEMS: usize = 20;
    let s = &app.s;
    let picked = s.selected_elements();
    if picked.is_empty() {
        return String::new();
    }
    let layer_name = |l| s.timeline().layers.iter().find(|x| x.id == l).map_or_else(String::new, |x| x.name.clone());
    let paint = |p: &Option<Paint>| match p {
        Some(Paint::Solid(c)) => c.to_hex(),
        // i18n-exempt: read by the model, not shown
        Some(_) => "gradient".to_string(),
        // i18n-exempt: read by the model, not shown
        None => "none".to_string(),
    };
    let mut lines: Vec<String> = picked
        .iter()
        .take(MAX_ITEMS)
        .map(|(l, e)| {
            let what = match &e.kind {
                // i18n-exempt: read by the model, not shown
                ElementKind::Shape(sh) => format!("shape, fill {}, stroke {}", paint(&sh.fill), sh.stroke.as_ref().map_or_else(|| "none".to_string(), |st| format!("{} {}px", st.color.to_hex(), st.width))),
                // i18n-exempt: read by the model, not shown
                ElementKind::Symbol { symbol, .. } => format!("instance of symbol '{}'", s.doc.symbol(*symbol).map_or("?", |x| x.name.as_str())),
                // i18n-exempt: read by the model, not shown
                ElementKind::Text(t) => format!("text '{}' ({}px {})", t.text.chars().take(60).collect::<String>(), t.size, t.font),
                ElementKind::Group { .. } => "group".to_string(),
                ElementKind::Camera => "camera".to_string(),
            };
            let r = s.element_bounds_on(*l, e.id);
            // i18n-exempt: read by the model, not shown
            let named = if e.name.is_empty() { String::new() } else { format!(" named '{}'", e.name) };
            // i18n-exempt: read by the model, not shown
            format!("- id {} on layer '{}': {what}{named}, at x {:.0} y {:.0}, {:.0} x {:.0}", e.id.0, layer_name(*l), r.min.x, r.min.y, r.max.x - r.min.x, r.max.y - r.min.y)
        })
        .collect();
    if picked.len() > MAX_ITEMS {
        // i18n-exempt: read by the model, not shown
        lines.push(format!("- and {} more", picked.len() - MAX_ITEMS));
    }
    // i18n-exempt: read by the model, not shown
    format!("Selected now (what 'this', 'it' or 'the selection' means; commands act on it):\n{}", lines.join("\n"))
}

/// The chip over the message box: the layer and the selection the next message carries.
fn context_hint(app: &App) -> String {
    let layer = app.s.timeline().layers.iter().find(|l| l.id == app.s.layer).map_or_else(String::new, |l| l.name.clone());
    let n = app.s.selection.len();
    if n == 0 { tr!("{layer} · nothing selected", layer = layer) } else { tr!("{layer} · {count} selected", layer = layer, count = n) }
}

/// Whether the chat panel is on screen.
fn is_open(app: &App) -> bool {
    app.panel_visible(Panel::Assistant)
}

/// Opens the chat panel (Commands › AI Assistant, the round button).
pub fn open(app: &mut App) {
    app.assistant.cur().load();
    app.show_panel(Panel::Assistant);
}

/// The folder the assistant's commands may read and write: the document's, or the settings
/// folder's `Assistant files` while the document is unsaved.
pub(crate) fn files_folder(app: &App) -> Option<PathBuf> {
    // i18n-exempt: a folder's name on disk, the same in every language
    app.s.path.as_deref().and_then(Path::parent).filter(|p| !p.as_os_str().is_empty()).map(Path::to_path_buf).or_else(|| crate::platform::config_dir().map(|d| d.join("Assistant files")))
}

/// The pictures the person attached most recently in this chat: a reply after them ("option 2",
/// "now animate it") still has them.
fn latest_pictures(turns: &[Turn]) -> Vec<Picture> {
    turns.iter().rev().find_map(|t| if let Turn::User { pictures, .. } = t { (!pictures.is_empty()).then(|| pictures.clone()) } else { None }).unwrap_or_default()
}

/// Where files written into `dir` really land. When AniCraft runs inside another app's package
/// (started from the Claude app, say), Windows redirects new files under AppData into that
/// package's own folder, so a file AniCraft just wrote resolves somewhere else than `dir` does,
/// and the folder check refuses it. A small marker file shows where writes go.
fn landing_folder(dir: &Path) -> Option<PathBuf> {
    let in_settings = crate::platform::config_dir().is_some_and(|c| dir.starts_with(c));
    if !in_settings {
        return None;
    }
    // i18n-exempt: a file's name on disk
    let marker = dir.join(".landing");
    if !marker.is_file() {
        std::fs::write(&marker, b"").ok()?;
    }
    let real = std::fs::canonicalize(&marker).ok()?.parent()?.to_path_buf();
    let same = std::fs::canonicalize(dir).ok().is_some_and(|d| d == real);
    (!same).then_some(real)
}

/// A character being built from a picture: one step, and its end (the answer, or the usual
/// exchange when it couldn't, or to add the motion the message asked for).
fn poll_character(app: &mut App, ctx: &egui::Context, i: usize) {
    use crate::assistant_character::Outcome;
    let Some(job) = app.assistant.tabs[i].character.take() else { return };
    match crate::assistant_character::step(app, ctx, job) {
        Outcome::Going(job) => {
            app.assistant.tabs[i].character = Some(job);
            ctx.request_repaint_after(std::time::Duration::from_millis(100));
        }
        Outcome::Built { text, usage, motion } => {
            let state = motion.then(|| app_state(app));
            let a = &mut app.assistant.tabs[i];
            a.turns.push(Turn::Assistant { text, calls: Vec::new(), raw: None, usage });
            a.unsaved = true;
            a.rounds += 1;
            if motion {
                a.request(ctx, state);
            } else {
                a.service = None;
            }
        }
        Outcome::Failed(e) => {
            let state = app_state(app);
            let a = &mut app.assistant.tabs[i];
            a.turns.push(Turn::Note(tr!("Couldn't build the layers by myself ({reason}): the AI does it instead.", reason = e)));
            a.unsaved = true;
            a.request(ctx, Some(state));
        }
    }
}

/// Runs one tool on the window's document.
pub(crate) fn run_tool(app: &mut App, call: &Call) -> ToolOut {
    let fail = |text: String| ToolOut { call_id: call.id.clone(), text, is_error: true, png: None };
    // i18n-exempt: read by the model, not shown
    let Some(dir) = files_folder(app) else { return fail("there is no folder for files".into()) };
    if let Err(e) = std::fs::create_dir_all(&dir) {
        return fail(format!("{}: {e}", anicraft_engine::access::display(&dir)));
    }
    // Files may land in a redirected folder (see landing_folder): it is read and written too.
    let landing = landing_folder(&dir);
    let read: Vec<PathBuf> = std::iter::once(dir.clone()).chain(landing.clone()).collect();
    let roots = match Roots::new(&read, Some(landing.as_deref().unwrap_or(&dir))) {
        Ok(r) => Arc::new(r),
        Err(e) => return fail(e),
    };
    match anicraft_cli::mcp::call_tool_in(&mut crate::remote::Live(app), &call.name, &call.args, Some(&roots)) {
        Ok(v) => {
            let mut out = ToolOut { call_id: call.id.clone(), text: String::new(), is_error: v.get("isError").and_then(Value::as_bool).unwrap_or(false), png: None };
            for item in v.get("content").and_then(Value::as_array).into_iter().flatten() {
                match item.get("type").and_then(Value::as_str) {
                    Some("text") => {
                        if !out.text.is_empty() {
                            out.text.push('\n');
                        }
                        out.text.push_str(item.get("text").and_then(Value::as_str).unwrap_or(""));
                    }
                    Some("image") => out.png = item.get("data").and_then(Value::as_str).map(str::to_string),
                    _ => {}
                }
            }
            out
        }
        Err(e) => fail(e),
    }
}

/// Takes in what the threads answered and runs the tools the model asked for.
fn poll(app: &mut App, ctx: &egui::Context) {
    for i in 0..app.assistant.tabs.len() {
        poll_tab(app, ctx, i);
    }
}

/// [`poll`] for one chat.
fn poll_tab(app: &mut App, ctx: &egui::Context, i: usize) {
    poll_character(app, ctx, i);
    let a = &mut app.assistant.tabs[i];
    a.poll_app_jobs();
    if let Some(rx) = &a.fetching {
        match rx.try_recv() {
            Ok(Ok(list)) => {
                let n = list.len();
                a.models = list;
                a.fetching = None;
                let id = a.prov().id;
                // A chat model to start with, until one is picked; a picked one the service no
                // longer lists (or that isn't a chat model) is replaced too.
                let current = a.model();
                if (current.is_empty() || !a.models.contains(&current))
                    && let Some(m) = net::suggested_model(&a.models)
                {
                    a.settings.models.insert(id.to_string(), m);
                    a.save_settings();
                }
                a.notice = Some((tr!("{count} models found.", count = n), false));
            }
            Ok(Err(e)) => {
                a.fetching = None;
                a.notice = Some((tr!("Couldn't fetch the models: {reason}", reason = e), true));
            }
            Err(TryRecvError::Empty) => {}
            Err(TryRecvError::Disconnected) => a.fetching = None,
        }
    }
    if let Some((key, rx)) = &a.checking {
        match rx.try_recv() {
            Ok(r) => {
                let key = key.clone();
                a.checks.insert(key, r);
                a.checking = None;
            }
            Err(TryRecvError::Empty) => {}
            Err(TryRecvError::Disconnected) => a.checking = None,
        }
    }
    if let Some(rx) = &a.picking {
        match rx.try_recv() {
            Ok(picked) => {
                a.picking = None;
                match picked {
                    Some(Ok(pic)) => a.attached.push(pic),
                    Some(Err(e)) => a.notice = Some((e, true)),
                    None => {}
                }
            }
            Err(TryRecvError::Empty) => {}
            Err(TryRecvError::Disconnected) => a.picking = None,
        }
    }
    if let Some(rx) = &a.waiting {
        match rx.try_recv() {
            Ok(Ok(reply)) => {
                a.waiting = None;
                let done = reply.calls.is_empty();
                a.queue = reply.calls.iter().cloned().collect();
                a.turns.push(Turn::Assistant { text: reply.text, calls: reply.calls, raw: reply.raw, usage: reply.usage });
                a.unsaved = true;
                a.rounds += 1;
                if done {
                    a.service = None;
                }
            }
            Ok(Err(e)) => {
                a.waiting = None;
                a.service = None;
                // In the conversation, where it can't be missed (it is never sent).
                a.turns.push(Turn::Note(tr!("The service answered with a problem: {reason}", reason = e)));
                a.unsaved = true;
                a.notice = None;
            }
            Err(TryRecvError::Empty) => {}
            Err(TryRecvError::Disconnected) => a.waiting = None,
        }
    }
    // The tools, one at a time, never inside the person's own drag.
    while let Some(call) = app.assistant.tabs[i].queue.front().cloned() {
        let changes = anicraft_cli::mcp::tool_changes_document(&call.name);
        let dragging = crate::remote::person_is_dragging(app, ctx);
        if changes && dragging {
            ctx.request_repaint_after(std::time::Duration::from_millis(50));
            return;
        }
        app.assistant.tabs[i].queue.pop_front();
        if changes && app.s.in_gesture() {
            // A typed property change still open: it becomes its own undo step first.
            app.s.end_gesture();
        }
        let out = run_tool(app, &call);
        app.assistant.tabs[i].outs.push(out);
    }
    app.assistant.tabs[i].files_dir = files_folder(app);
    // An app hears back when its steps failed, with the document as it is now; after a
    // drawing's steps ran, it is also shown the frame to check and correct it.
    let app_turn = app.assistant.tabs[i].service.as_ref().is_some_and(|s| s.protocol == Protocol::App) && !app.assistant.tabs[i].outs.is_empty();
    let state = app_turn.then(|| app_state(app));
    let look = {
        let a = &app.assistant.tabs[i];
        let drawing = a.turns.iter().rev().find_map(|t| if let Turn::User { text, .. } = t { Some(crate::assistant_cli::wants_drawing(text, !latest_pictures(&a.turns).is_empty())) } else { None }).unwrap_or(false);
        app_turn && drawing && a.looks < crate::assistant_cli::LOOKS && a.rounds < crate::assistant_cli::MAX_ROUNDS && !a.outs.iter().any(|o| o.is_error)
    };
    let shot = if look { frame_png(app) } else { None };
    let a = &mut app.assistant.tabs[i];
    if !a.outs.is_empty() {
        let failed = a.outs.iter().any(|o| o.is_error);
        a.turns.push(Turn::Results(std::mem::take(&mut a.outs)));
        a.unsaved = true;
        if app_turn {
            if let Some(data) = shot {
                a.looks += 1;
                // i18n-exempt: a file's name, read by the model
                a.look = Some(Picture { name: "frame-now.png".into(), mime: "image/png".into(), data });
                a.request(ctx, state);
            } else if failed && a.rounds < crate::assistant_cli::MAX_ROUNDS {
                a.request(ctx, state);
            } else {
                a.service = None;
            }
        } else if a.rounds >= MAX_ROUNDS {
            a.service = None;
            a.notice = Some((tr!("Stopped after {count} steps. Send another message to carry on.", count = MAX_ROUNDS), true));
        } else {
            a.request(ctx, None);
        }
    }
    // Kept in the history once an exchange is over.
    if a.unsaved && !a.busy() {
        a.save_chat();
    }
}

/// A line saying what a tool call did, for the conversation.
fn describe(c: &Call) -> String {
    let command = |v: &Value| v.get("command").and_then(Value::as_str).unwrap_or("?").to_string();
    match c.name.as_str() {
        "anicraft_run" => tr!("▸ Ran {command}", command = command(&c.args)),
        "anicraft_run_script" => {
            let steps: Vec<String> = c.args.get("steps").and_then(Value::as_array).map(|s| s.iter().map(command).collect()).unwrap_or_default();
            tr!("▸ Ran {count} commands: {list}", count = steps.len(), list = steps.join(", "))
        }
        "anicraft_commands" => tr!("▸ Looked up commands: {words}", words = c.args.get("filter").and_then(Value::as_str).unwrap_or("all")),
        "anicraft_document" => tr!("▸ Read the document").into(),
        "anicraft_render" => tr!("▸ Looked at the frame").into(),
        other => tr!("▸ {tool}", tool = other),
    }
}

/// The first line of a tool's error, short enough for the conversation.
fn short(s: &str) -> String {
    let line = s.lines().next().unwrap_or("");
    if line.chars().count() > 160 { format!("{}…", line.chars().take(160).collect::<String>()) } else { line.to_string() }
}

/// One button of the floating dock, and the gap between them, in points.
const DOCK_ITEM: f32 = 34.0;
const DOCK_GAP: f32 = 6.0;
/// The grip the dock is dragged by.
const DOCK_GRIP: f32 = 16.0;
/// Room kept between the dock and the window's edges.
const DOCK_MARGIN: f32 = 6.0;

/// The dock's size: the grip, then Claude, ChatGPT, Gemini and more.
fn dock_size() -> egui::Vec2 {
    vec2(10.0 + DOCK_GRIP + 4.0 * (DOCK_ITEM + DOCK_GAP), DOCK_ITEM + 12.0)
}

/// Where the dock's centre goes: where it was dragged to, kept inside the window, or by default
/// the stage's bottom-right corner, above the zoom readout.
fn dock_centre(app: &App, window: egui::Rect) -> egui::Pos2 {
    let half = dock_size() / 2.0;
    let default = app.stage_cache.canvas.right_bottom() + vec2(-(half.x + 16.0), -(half.y + 40.0));
    let at = app.assistant.tabs.get(app.assistant.current).and_then(|t| t.settings.button).map_or(default, |[x, y]| window.right_bottom() + vec2(x, y));
    let room = egui::Rect::from_min_max(window.min + half + vec2(DOCK_MARGIN, DOCK_MARGIN), window.max - half - vec2(DOCK_MARGIN, DOCK_MARGIN));
    if room.is_positive() { room.clamp(at) } else { window.center() }
}

/// The floating dock while the chat is closed: Claude, ChatGPT, Gemini and more, each with a dot
/// (green: ready; yellow: needs a sign-in or a key), in the stage's corner until you drag it by
/// its grip somewhere else (it stays there, kept in `assistant.json`). A click opens the chat on
/// that service; the more button opens the AI extensions. A dot circles the grip while a chat is
/// working.
fn floating_button(app: &mut App, ctx: &egui::Context) {
    if is_open(app) || app.start.is_some() || app.stage_cache.canvas.width() < 120.0 {
        return;
    }
    app.assistant.cur().load();
    let window = ctx.content_rect();
    let centre = dock_centre(app, window);
    let size = dock_size();
    let busy = app.assistant.any_busy();
    let mut picked: Option<&'static str> = None;
    let mut moved = None;
    let mut dropped = false;
    egui::Area::new(Id::unique("ai_assistant_dock")).order(egui::Order::Foreground).fixed_pos(centre - size / 2.0).show(ctx, |ui| {
        let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
        let p = ui.painter();
        p.rect_filled(rect.translate(vec2(0.0, 2.0)), size.y / 2.0, T.stage_shadow);
        p.rect_filled(rect, size.y / 2.0, T.panel);
        p.rect_stroke(rect, size.y / 2.0, egui::Stroke::new(1.0, T.border), egui::StrokeKind::Inside);
        // The grip: drag the dock by it.
        let grip = egui::Rect::from_min_size(rect.min + vec2(8.0, 6.0), vec2(DOCK_GRIP, DOCK_ITEM));
        let g = ui.interact(grip, ui.scope_id().with("ai_dock_grip"), egui::Sense::drag());
        for row in 0..3 {
            for col in 0..2 {
                let at = grip.center() + vec2(-3.0 + 6.0 * col as f32, -6.0 + 6.0 * row as f32);
                p.circle_filled(at, 1.4, if g.hovered() || g.dragged() { T.icon_hot } else { T.text_faint });
            }
        }
        if busy {
            let t = ui.input(|i| i.time) as f32;
            p.circle_filled(grip.center() + vec2((t * 4.0).cos(), (t * 4.0).sin()) * 9.0, 2.0, T.accent_text);
            ui.ctx().request_repaint();
        }
        if g.dragged() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
            moved = Some(g.drag_delta());
        } else if g.hovered() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::Grab);
        }
        dropped = g.drag_stopped();
        crate::a11y::control(ui, &g, egui::Role::Button, tr!("Move the AI dock (drag)"), None);
        g.on_hover_text(tr!("Drag to move"));
        // The services.
        for (k, id) in QUICK.iter().copied().chain(["more"]).enumerate() {
            let c = egui::pos2(grip.right() + 4.0 + DOCK_ITEM / 2.0 + k as f32 * (DOCK_ITEM + DOCK_GAP), rect.center().y);
            let r = egui::Rect::from_center_size(c, vec2(DOCK_ITEM, DOCK_ITEM));
            let resp = ui.interact(r, ui.scope_id().with(("ai_dock", k)), egui::Sense::click());
            let (icon, tint) = service_look(id);
            p.circle_filled(c, DOCK_ITEM / 2.0, if resp.hovered() { T.hover } else { T.header });
            crate::icons::paint(p, egui::Rect::from_center_size(c, vec2(18.0, 18.0)), icon, tint);
            let (name, ready) = if id == "more" {
                (tr!("More services and AI extensions").to_string(), None)
            } else {
                let (ok, status) = service_status(id);
                (format!("{} · {}", provider(id).map_or("", |p| crate::i18n::t(p.name)), status), Some(ok))
            };
            if let Some(ok) = ready {
                let d = c + vec2(DOCK_ITEM * 0.33, DOCK_ITEM * 0.33);
                p.circle_filled(d, 4.5, T.panel);
                p.circle_filled(d, 3.2, if ok { T.ok } else { T.hint_start });
            }
            if resp.has_focus() {
                p.circle_stroke(c, DOCK_ITEM / 2.0 + 2.0, egui::Stroke::new(2.0, T.accent_text));
            }
            if resp.hovered() {
                ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
            }
            crate::a11y::control(ui, &resp, egui::Role::Button, &name, None);
            if resp.on_hover_text(crate::a11y::with_key(&name, Some("Ctrl+Alt+I"))).clicked() {
                picked = Some(id);
            }
        }
    });
    if let Some(delta) = moved {
        let at = centre + delta - window.right_bottom();
        app.assistant.cur().settings.button = Some([at.x, at.y]);
    }
    if dropped {
        app.assistant.cur().save_settings();
    }
    if let Some(id) = picked {
        if id == "more" {
            self::open(app);
            let a = app.assistant.cur();
            a.show_extensions = true;
            a.show_history = false;
        } else {
            pick_service(&mut app.assistant, id, ctx);
            self::open(app);
        }
    }
}

/// Each frame: takes in what the threads answered, runs the tools, and draws the round button
/// (the chat itself is the dock panel, `panel`).
pub fn show(app: &mut App, ctx: &egui::Context) {
    poll(app, ctx);
    floating_button(app, ctx);
}

/// The chat panel: a header (settings, earlier chats, this chat's title, new chat), the
/// settings when open, the conversation (or the earlier chats), and the message box with its
/// picture buttons, the model and Send.
pub fn panel(app: &mut App, ui: &mut egui::Ui) {
    app.assistant.cur().load();
    top_bar(&mut app.assistant, ui);
    let folder = files_folder(app).map(|d| anicraft_engine::access::display(&d)).unwrap_or_default();
    let ctx = ui.ctx().clone();
    let mut send = false;
    let mut frame_now = false;
    let hint = context_hint(app);
    {
        let a = app.assistant.cur();
        let busy = a.busy();
        let p = a.prov();
        if (p.needs_key || p.id == "custom") && a.has_key.is_none() {
            a.has_key = Some(matches!(keys::load(p.id), Ok(Some(_))));
        }
        // Ready: a key saved (or none needed); for an app, installed and signed in.
        let ready = if p.protocol == Protocol::App {
            !matches!(a.check(), Some(Err(_))) && crate::assistant_cli::signed_in(p.id) != crate::assistant_cli::SignIn::No
        } else {
            !p.needs_key || a.has_key == Some(true)
        };
        // Open by itself until a key is saved; then as the person leaves it.
        let settings_open = a.show_settings.unwrap_or(!ready) && !a.show_extensions;
        // An app with a newer version: offered at the top, once looked up.
        if p.protocol == Protocol::App {
            a.check_versions(&ctx);
            let update = a.versions.get(p.id).and_then(|v| v.update().map(|(x, y)| (x.to_string(), y.to_string())));
            if let Some((now, newest)) = update {
                let installing = a.app_job.is_some();
                ui.horizontal_wrapped(|ui| {
                    ui.label(text(Type::Caption, tr!("{app} {newest} is out (you have {now}).", app = p.base_url, newest = newest, now = now)));
                    if ui.add_enabled(!installing && !busy && crate::assistant_cli::npm().is_some(), Button::new(tr!("Update"))).clicked() {
                        a.install_app(&ctx);
                    }
                    if installing {
                        ui.spinner();
                    }
                });
                ui.separator();
            }
        }
        if settings_open {
            settings(a, ui, &ctx, busy, &folder);
        }
        // The model list is fetched, and the picked model checked, once and by themselves.
        let p = a.prov();
        if !a.asked_models && a.fetching.is_none() && !busy && (a.has_key == Some(true) || !p.needs_key) && !a.base_url().is_empty() {
            a.fetch_models(&ctx);
        }
        if !busy && a.fetching.is_none() {
            a.start_check(&ctx);
        }
        if let Some((said, problem)) = &a.notice {
            if *problem {
                ui.label(text(Type::Label, tr!("⚠ {message}", message = said)).color(T.danger));
            } else {
                ui.label(text(Type::Caption, said.as_str()));
            }
        }
        let input_lines = a.input.lines().count().clamp(2, 6);
        let input_extra = (input_lines as f32 * 18.0).min(110.0) - 36.0;
        let reserve = 112.0 + input_extra + if a.attached.is_empty() { 0.0 } else { 34.0 };
        let height = (ui.available_height() - reserve).max(60.0);
        if a.show_extensions {
            extensions(a, ui, height, &ctx);
        } else if a.show_history {
            history_list(a, ui, height);
        } else {
            conversation(a, ui, height, &mut send);
        }
        ui.add_space(4.0);
        composer(a, ui, &ctx, busy, &mut send, &mut frame_now, &hint);
    }
    if frame_now {
        attach_frame(app);
    }
    if std::mem::take(&mut app.assistant.cur().undo_now) {
        app.run("edit.undo", serde_json::json!({}));
    }
    if send {
        // An app reads the document only from its message, so it gets the whole of it.
        let state = if app.assistant.cur().prov().protocol == Protocol::App { app_state(app) } else { document_state(app) };
        app.assistant.cur().send(&ctx, state);
    }
}

/// The services on the bar: your own plan for Claude and ChatGPT, and Gemini on its free-tier
/// key; the fourth button lists the rest (open-source models on this computer, API services).
const QUICK: [&str; 3] = ["claude-code", "codex", "antigravity"];

/// A quick service's name on its button.
fn quick_label(id: &str) -> &'static str {
    match id {
        "claude-code" => tr!("Claude"),
        "codex" => tr!("ChatGPT"),
        _ => tr!("Gemini"),
    }
}

/// A service's icon and the theme colour it is drawn in (AniCraft's own icons, not the
/// companies' marks; theme hues, so every theme applies).
fn service_look(id: &str) -> (Icon, egui::Color32) {
    match id {
        "claude-code" | "anthropic" => (Icon::SvcClaude, T.tween_shape),
        "codex" | "openai" => (Icon::SvcCodex, T.kind_graphic),
        "gemini" | "antigravity" => (Icon::SvcGemini, T.tween_motion),
        _ => (Icon::SvcMore, T.icon),
    }
}

/// Whether a service can be chatted with now, and the status line saying so.
fn service_status(id: &str) -> (bool, String) {
    use crate::assistant_cli::SignIn;
    let Some(p) = provider(id) else { return (false, String::new()) };
    if p.protocol == Protocol::App {
        if crate::assistant_cli::find(p.base_url).is_none() {
            return (false, tr!("Not installed yet").into());
        }
        return match crate::assistant_cli::signed_in(p.id) {
            SignIn::Yes(with) => (true, tr!("Signed in · {what}", what = with)),
            SignIn::No => (false, tr!("Not signed in").into()),
        };
    }
    if !p.needs_key {
        return (true, tr!("Runs without a key").into());
    }
    match keys::load(p.id) {
        Ok(Some(_)) => (true, tr!("Key saved").into()),
        _ => (false, tr!("Needs an API key").into()),
    }
}

/// Shows `id`'s chat: the tab that has it, else this chat if it is still empty, else a new tab.
fn pick_service(all: &mut Assistants, id: &'static str, ctx: &egui::Context) {
    if let Some(i) = all.tabs.iter().position(|t| t.prov().id == id) {
        all.current = i;
    } else {
        let cur = all.cur();
        if cur.turns.is_empty() && !cur.busy() {
            cur.settings.provider = id.to_string();
            cur.changed_service(ctx);
        } else {
            all.open_tab(id);
        }
    }
    let a = all.cur();
    a.show_extensions = false;
    a.show_history = false;
}

/// The width of every button in the top row (services and the buttons beside them).
const TOP_BUTTON: f32 = 28.0;

/// A button of the top row: an icon button as wide as the service buttons.
fn top_button(ui: &mut egui::Ui, tip: &str, on: Option<bool>, icon: Icon) -> egui::Response {
    crate::timeline::icon_button_wide(ui, tip, on, icon, TOP_BUTTON)
}

/// One button of the service bar: the icon, with the name beside it when it is the chat's
/// service and there is room.
fn service_button(ui: &mut egui::Ui, (icon, tint): (Icon, egui::Color32), label: &str, name: &str, on: bool, (wide, ready, busy): (bool, Option<bool>, bool)) -> egui::Response {
    let font = crate::theme::font(Type::Label);
    let shown = on && wide;
    let text_w = if shown { ui.fonts_mut(|f| f.layout_no_wrap(label.to_string(), font.clone(), T.on_active).rect.width()) + 8.0 } else { 0.0 };
    let (rect, resp) = ui.allocate_exact_size(vec2(TOP_BUTTON + text_w, crate::theme::TARGET), egui::Sense::click());
    let fill = if on {
        T.active
    } else if resp.hovered() {
        T.hover
    } else {
        egui::Color32::TRANSPARENT
    };
    ui.painter().rect_filled(rect, T.rc() * 2.0, fill);
    let icon_rect = egui::Rect::from_center_size(egui::pos2(rect.left() + TOP_BUTTON / 2.0, rect.center().y), vec2(16.0, 16.0));
    crate::icons::paint(ui.painter(), icon_rect, icon, if on || resp.hovered() { tint } else { T.icon });
    if ready.is_some() || busy {
        let d = icon_rect.right_bottom() + vec2(1.0, 0.0);
        let dot = if busy {
            T.accent_text
        } else if ready == Some(true) {
            T.ok
        } else {
            T.hint_start
        };
        ui.painter().circle_filled(d, 3.8, if on { T.active } else { T.header });
        ui.painter().circle_filled(d, 2.6, dot);
    }
    if shown {
        ui.painter().text(egui::pos2(rect.left() + TOP_BUTTON - 2.0, rect.center().y), egui::Align2::LEFT_CENTER, label, font, T.on_active);
    }
    if resp.has_focus() {
        crate::a11y::focus_ring(ui, &resp);
    }
    crate::a11y::control(ui, &resp, egui::Role::Button, name, Some(on));
    resp.on_hover_text(name)
}

/// The top of the panel (option 1): the service bar (Claude, ChatGPT, Gemini, more; a dot on
/// each says whether it is signed in or has its key, blue while its chat is working, and its
/// tooltip says how), then earlier chats, new chat (pencil) and the ⋯ menu (AI extensions,
/// settings). Each service keeps its own chat: its icon switches to it.
fn top_bar(all: &mut Assistants, ui: &mut egui::Ui) {
    let ctx = ui.ctx().clone();
    let cur_id = all.cur().prov().id;
    let working: Vec<&'static str> = all.tabs.iter().filter(|t| t.busy()).map(|t| t.prov().id).collect();
    let mut pick: Option<&'static str> = None;
    // One row: the services on the left, the buttons anchored to the right; a dock too narrow
    // for both puts the buttons on a second row.
    const GAP: f32 = 2.0;
    let services_w = 4.0 * TOP_BUTTON + 3.0 * GAP;
    let buttons_w = 3.0 * TOP_BUTTON + 2.0 * GAP;
    let one_row = ui.available_width() >= services_w + buttons_w + 16.0;
    let services = |ui: &mut egui::Ui, pick: &mut Option<&'static str>| {
        ui.spacing_mut().item_spacing.x = GAP;
        for id in QUICK {
            let (ok, status) = service_status(id);
            let busy = working.contains(&id);
            let name = if busy { tr!("{name} · working…", name = provider(id).map_or("", |p| crate::i18n::t(p.name))) } else { format!("{} · {}", provider(id).map_or("", |p| crate::i18n::t(p.name)), status) };
            if service_button(ui, service_look(id), quick_label(id), &name, cur_id == id, (false, Some(ok), busy)).clicked() {
                *pick = Some(id);
            }
        }
        let other = !QUICK.contains(&cur_id);
        let label = if other { crate::i18n::t(provider(cur_id).map_or("", |p| p.short)) } else { tr!("More") };
        let more_busy = working.iter().any(|id| !QUICK.contains(id));
        let more = service_button(ui, (Icon::SvcMore, T.icon_hot), label, tr!("API services: OpenAI, Anthropic, Gemini, NVIDIA, OpenRouter, Groq, open-source models on this computer (Ollama) and others, each with its key"), other, (false, None, more_busy));
        egui::Popup::menu(&more).show(|ui| {
            ui.label(text(Type::Caption, tr!("API services (each with its own key)")));
            for q in PROVIDERS.iter().filter(|q| q.protocol != Protocol::App) {
                if ui.button(crate::i18n::t(q.name)).clicked() {
                    *pick = Some(q.id);
                }
            }
        });
    };
    // Drawn right to left: ⋯ at the edge, then new chat, earlier chats.
    let buttons = |ui: &mut egui::Ui, a: &mut Assistant| {
        ui.spacing_mut().item_spacing.x = GAP;
        let busy = a.busy();
        let menu = top_button(ui, tr!("More: AI extensions and settings"), None, Icon::Ellipsis);
        egui::Popup::menu(&menu).show(|ui| {
            if ui.button(tr!("AI extensions: install and sign in")).clicked() {
                a.show_extensions = true;
                a.show_history = false;
            }
            if ui.button(tr!("Settings: service, key and models")).clicked() {
                a.show_settings = Some(true);
                a.show_extensions = false;
                a.show_history = false;
            }
        });
        let can_new = !busy && (!a.turns.is_empty() || a.show_history || a.show_extensions);
        if ui.add_enabled_ui(can_new, |ui| top_button(ui, tr!("New chat"), None, Icon::Pencil)).inner.clicked() {
            a.new_chat();
            a.show_extensions = false;
        }
        if top_button(ui, tr!("Earlier chats"), Some(a.show_history), Icon::PanelHistory).clicked() {
            a.show_history = !a.show_history;
            a.show_extensions = false;
            if a.show_history {
                a.refresh_history();
            }
        }
    };
    if one_row {
        ui.horizontal(|ui| {
            services(ui, &mut pick);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| buttons(ui, all.cur()));
        });
    } else {
        ui.horizontal(|ui| services(ui, &mut pick));
        ui.horizontal(|ui| {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| buttons(ui, all.cur()));
        });
    }
    if let Some(id) = pick {
        pick_service(all, id, &ctx);
    }
    ui.separator();
}

/// One line on what a service is and what it needs.
fn service_blurb(id: &str) -> &'static str {
    match id {
        "claude-code" => tr!("Anthropic's Claude Code, on your Claude Pro or Max plan. Install once, then sign in."),
        "codex" => tr!("OpenAI's Codex, on your ChatGPT Plus or Pro plan. Comes with AniCraft: just sign in."),
        "antigravity" => tr!("Google's Antigravity agent with Gemini (and more models), on your Google account: no key. Install Antigravity once, then sign in."),
        "openai" => tr!("OpenAI's models with an API key (paid per use). Sees pictures."),
        "anthropic" => tr!("Claude models with an API key (paid per use). Sees pictures."),
        "gemini" => tr!("Gemini models with an API key, free tier included. Sees pictures."),
        "nvidia" => tr!("Open models (Llama, Mistral and more) hosted by NVIDIA, with an API key; free credits to start."),
        "openrouter" => tr!("Hundreds of models, many open-source and some free, with one API key."),
        "groq" => tr!("Fast open-source models (Llama, Qwen and more) with an API key; free tier."),
        "ollama" => tr!("Open-source models running on this computer: free and private. Needs Ollama installed and running."),
        _ => tr!("Any service that speaks the OpenAI API (LM Studio, vLLM, DeepSeek and others)."),
    }
}

/// The sign-in card: shown in place of the conversation while the chat's app isn't installed
/// or signed in, so nothing is sent until it is.
fn sign_in_card(a: &mut Assistant, ui: &mut egui::Ui, p: &'static Provider, installed: bool) {
    let ctx = ui.ctx().clone();
    ui.add_space(24.0);
    ui.vertical_centered(|ui| {
        let (r, _) = ui.allocate_exact_size(vec2(40.0, 40.0), egui::Sense::hover());
        crate::icons::paint(ui.painter(), r, Icon::Assistant, T.accent_text);
        ui.add_space(6.0);
        let short = crate::i18n::t(p.short);
        ui.label(text(Type::Title, if installed { tr!("Sign in to {app}", app = short) } else { tr!("Install {app}", app = short) }));
        ui.label(text(Type::Caption, service_blurb(p.id)));
        ui.add_space(10.0);
        let installing = a.app_job.is_some();
        if !installed {
            if crate::assistant_cli::npm().is_some() {
                if ui.add_enabled(!installing, Button::new(text(Type::Body, tr!("Install {app}", app = short)))).clicked() {
                    a.install_app(&ctx);
                }
                if installing {
                    ui.spinner();
                }
            } else {
                ui.label(text(Type::Caption, tr!("Open the settings (the sliders) for how to install it.")));
            }
        } else if let Some(program) = crate::assistant_cli::find(p.base_url) {
            if ui.button(text(Type::Body, tr!("Sign in to {app}", app = short))).on_hover_text(tr!("Opens the app in a terminal: sign in there with your own plan, then close it.")).clicked()
                && let Err(e) = crate::assistant_cli::sign_in(&program, p.id)
            {
                a.notice = Some((e, true));
            }
            ui.label(text(Type::Caption, tr!("A window opens: sign in there with your own plan (AniCraft never sees your password), then come back.")));
        }
    });
}

/// The AI extensions: every service as a card, with what it is, whether it is installed and
/// signed in, and Install, Update, Sign in and Open chat.
fn extensions(a: &mut Assistant, ui: &mut egui::Ui, height: f32, ctx: &egui::Context) {
    use crate::assistant_cli::SignIn;
    let mut open = None;
    egui::ScrollArea::vertical().id_salt("ai_extensions").max_height(height).min_scrolled_height(height).auto_shrink([false, false]).show(ui, |ui| {
        let width = ui.available_width();
        let card = |ui: &mut egui::Ui, add: &mut dyn FnMut(&mut egui::Ui)| {
            egui::Frame::NONE.fill(T.header).corner_radius(T.rc() * 2.0).inner_margin(egui::Margin::symmetric(10, 8)).show(ui, |ui| {
                ui.set_width(width - 20.0);
                add(ui);
            });
            ui.add_space(6.0);
        };
        ui.label(text(Type::Heading, tr!("Your own plan")));
        ui.add_space(4.0);
        for q in PROVIDERS.iter().filter(|q| q.protocol == Protocol::App) {
            a.check_versions_for(q.id, ctx);
            let located = crate::assistant_cli::locate(q.base_url);
            let signed = crate::assistant_cli::signed_in(q.id);
            let versions = a.versions.get(q.id).cloned();
            let installing = a.app_job.as_ref().is_some_and(|(id, _)| id == q.id);
            card(ui, &mut |ui| {
                ui.label(text(Type::Body, crate::i18n::t(q.name)).strong());
                ui.label(text(Type::Caption, service_blurb(q.id)));
                match &located {
                    Some(_) => {
                        let v = versions.as_ref().and_then(|v| v.installed.clone()).unwrap_or_default();
                        ui.label(text(Type::Caption, tr!("✓ Installed {version}", version = v)).color(T.ok));
                    }
                    None => {
                        ui.label(text(Type::Caption, tr!("Not installed")).color(T.text_dim));
                    }
                }
                match &signed {
                    SignIn::Yes(with) => ui.label(text(Type::Caption, tr!("✓ Signed in with {what}", what = with)).color(T.ok)),
                    SignIn::No => ui.label(text(Type::Caption, tr!("Not signed in")).color(T.danger)),
                };
                ui.horizontal_wrapped(|ui| {
                    let npm = crate::assistant_cli::npm().is_some() || (q.id == "antigravity" && located.is_some());
                    if located.is_none() && q.id == "antigravity" {
                        ui.hyperlink_to(tr!("Get Antigravity"), q.key_page);
                    }
                    if located.is_none() && npm && q.id != "antigravity" && ui.add_enabled(!installing && a.app_job.is_none(), Button::new(tr!("Install"))).clicked() {
                        a.install_app_for(q.id, ctx);
                    }
                    if let Some((_, newest)) = versions.as_ref().and_then(|v| v.update().map(|(x, y)| (x.to_string(), y.to_string())))
                        && npm
                        && ui.add_enabled(a.app_job.is_none(), Button::new(tr!("Update to {version}", version = newest))).clicked()
                    {
                        a.install_app_for(q.id, ctx);
                    }
                    if installing {
                        ui.spinner();
                    }
                    if let Some((program, _)) = &located
                        && ui.button(if signed == SignIn::No { tr!("Sign in") } else { tr!("Sign in again") }).clicked()
                        && let Err(e) = crate::assistant_cli::sign_in(program, q.id)
                    {
                        a.notice = Some((e, true));
                    }
                    if located.is_some() && signed != SignIn::No && ui.button(tr!("Open chat")).clicked() {
                        open = Some((q.id, false));
                    }
                });
            });
        }
        ui.add_space(6.0);
        ui.label(text(Type::Heading, tr!("Open-source and API services")));
        ui.add_space(4.0);
        for q in PROVIDERS.iter().filter(|q| q.protocol != Protocol::App) {
            let has_key = !q.needs_key || matches!(keys::load(q.id), Ok(Some(_)));
            card(ui, &mut |ui| {
                ui.label(text(Type::Body, crate::i18n::t(q.name)).strong());
                ui.label(text(Type::Caption, service_blurb(q.id)));
                if q.needs_key {
                    if has_key {
                        ui.label(text(Type::Caption, tr!("✓ Key saved")).color(T.ok));
                    } else {
                        ui.label(text(Type::Caption, tr!("No key yet")).color(T.text_dim));
                    }
                }
                ui.horizontal_wrapped(|ui| {
                    if ui.button(if has_key { tr!("Open chat") } else { tr!("Add a key and open") }).clicked() {
                        open = Some((q.id, !has_key));
                    }
                    if !q.key_page.is_empty() {
                        ui.hyperlink_to(if q.needs_key { tr!("Get a key") } else { tr!("Get it") }, q.key_page);
                    }
                });
            });
        }
    });
    if let Some((id, settings)) = open {
        a.show_extensions = false;
        if a.prov().id != id {
            a.settings.provider = id.to_string();
            a.changed_service(ctx);
        }
        if settings {
            a.show_settings = Some(true);
        }
    }
}

/// The service, its key, the model list and where files go.
fn settings(a: &mut Assistant, ui: &mut egui::Ui, ctx: &egui::Context, busy: bool, folder: &str) {
    let p = a.prov();
    ui.label(text(Type::Label, tr!("Service")));
    let before = a.settings.provider.clone();
    ui.add_enabled_ui(!busy, |ui| {
        egui::ComboBox::from_id_salt("ai_service")
            .selected_text(crate::i18n::t(p.name))
            .width(ui.available_width())
            .show_ui(ui, |ui| {
                for q in PROVIDERS {
                    ui.selectable_value(&mut a.settings.provider, q.id.to_string(), crate::i18n::t(q.name));
                }
            })
            .response
            .set_name(tr!("Service"));
    });
    if a.settings.provider != before {
        a.changed_service(ctx);
    }
    let p = a.prov();
    if p.id == "custom" {
        let r = ui.add(TextEdit::singleline(&mut a.settings.custom_url).hint_text(tr!("Address, e.g. http://localhost:1234/v1")).desired_width(f32::INFINITY)).named(tr!("Service address"));
        if r.lost_focus() {
            a.models.clear();
            a.asked_models = false;
            a.save_settings();
        }
    }

    // An app on this computer: installed? signed in? (with the person's own plan, in the app)
    if p.protocol == Protocol::App {
        app_settings(a, ui, p);
    }

    // The key (Gemini CLI runs on the Gemini key).
    if p.needs_key || p.id == "custom" {
        if a.has_key == Some(true) {
            ui.horizontal_wrapped(|ui| {
                ui.label(text(Type::Caption, tr!("Key saved in {store}.", store = keys::where_kept(p.id))));
                if ui.add_enabled(!busy, Button::new(tr!("Remove key"))).clicked() {
                    match keys::forget(p.id) {
                        Ok(()) => {
                            a.has_key = Some(false);
                            a.models.clear();
                            a.notice = Some((tr!("Key removed.").into(), false));
                        }
                        Err(e) => a.notice = Some((tr!("The key couldn't be removed: {reason}", reason = e), true)),
                    }
                }
            });
        } else {
            let mut save = false;
            ui.horizontal_wrapped(|ui| {
                let field = TextEdit::singleline(&mut a.key_field).password(!a.show_key).hint_text(if p.id == "custom" { tr!("API key (if the service needs one)") } else { tr!("Paste your API key") }).desired_width((ui.available_width() - 150.0).max(ui.available_width().min(180.0)));
                let r = ui.add(field).named(tr!("API key"));
                save = r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                // Text fields have no right-click menu: the clipboard's text, in one click.
                if ui.button(tr!("Paste")).on_hover_text(tr!("Paste the key you copied")).clicked() {
                    match crate::platform::clipboard_text().map(|t| t.trim().to_string()).filter(|t| !t.is_empty()) {
                        Some(t) => a.key_field = t,
                        None => a.notice = Some((tr!("The clipboard has no text. Copy your key first.").into(), true)),
                    }
                }
                save |= ui.add_enabled(!a.key_field.trim().is_empty(), Button::new(tr!("Save key"))).clicked();
            });
            ui.checkbox(&mut a.show_key, tr!("Show the key while typing"));
            if save && !a.key_field.trim().is_empty() {
                match keys::save(p.id, &a.key_field) {
                    Ok(()) => {
                        a.key_field.clear();
                        a.has_key = Some(true);
                        a.notice = Some((tr!("Key saved in {store}.", store = keys::where_kept(p.id)), false));
                        a.fetch_models(ctx);
                    }
                    Err(e) => a.notice = Some((tr!("The key couldn't be saved in {store}: {reason}", store = keys::where_kept(p.id), reason = e), true)),
                }
            }
            ui.label(text(Type::Caption, tr!("Saved in {store}: it stays after AniCraft closes or the computer restarts, until you press Remove key. Sent only to {service}.", store = keys::where_kept(p.id), service = p.name)));
            if !p.key_page.is_empty() {
                ui.hyperlink_to(tr!("Get a key"), p.key_page);
            }
        }
    }

    // The models: fetched again on request, or typed when the service lists none.
    ui.horizontal_wrapped(|ui| {
        let fetching = a.fetching.is_some();
        if ui.add_enabled(!fetching && !busy, Button::new(if fetching { tr!("Fetching…") } else { tr!("Fetch models") })).clicked() {
            a.fetch_models(ctx);
        }
        if a.models.is_empty() {
            let mut typed = a.model();
            let r = ui.add_enabled(!busy, TextEdit::singleline(&mut typed).hint_text(tr!("or type a model id")).desired_width(ui.available_width())).named(tr!("Model"));
            if r.changed() {
                a.settings.models.insert(p.id.to_string(), typed);
                a.save_settings();
            }
        } else {
            ui.label(text(Type::Caption, trn!("{n} model; pick it under the message box.", "{n} models; pick one under the message box.", a.models.len())));
        }
    });
    if p.protocol == Protocol::OpenAi && !p.pictures {
        ui.label(text(Type::Caption, tr!("This service is sent text only: the assistant reads the document but doesn't see pictures.")));
    }
    if p.protocol == Protocol::App {
        ui.label(text(Type::Caption, tr!("The app answers with steps that AniCraft runs itself; it can't change anything else on this computer. It is sent text only.")));
    }
    let files = tr!("Files the assistant may read and write: {folder}", folder = folder);
    ui.add(egui::Label::new(text(Type::Caption, files.as_str())).truncate()).on_hover_text(files);
    ui.separator();
}

/// An app on this computer (Claude Code, Codex, Gemini CLI): whether it is installed, how to
/// install it, and Sign in, which opens the app in a terminal so the person signs in there with
/// their own plan. AniCraft never sees the sign-in.
fn app_settings(a: &mut Assistant, ui: &mut egui::Ui, p: &'static Provider) {
    use crate::assistant_cli::Source;
    let info = crate::assistant_cli::info(p.id);
    let ctx = ui.ctx().clone();
    a.check_versions(&ctx);
    let installing = a.app_job.as_ref().is_some_and(|(id, _)| id == p.id);
    let versions = a.versions.get(p.id).cloned();
    let can_install = crate::assistant_cli::npm().is_some();
    match crate::assistant_cli::locate(p.base_url) {
        Some((program, source)) => {
            let from = match source {
                Source::AniCraft => tr!("installed by AniCraft"),
                Source::Bundled => tr!("comes with AniCraft"),
                Source::System => tr!("installed on this computer"),
            };
            let version = versions.as_ref().and_then(|v| v.installed.clone()).unwrap_or_default();
            ui.label(text(Type::Caption, tr!("✓ {app} {version} ({from})", app = p.base_url, version = version, from = from)).color(T.ok)).on_hover_text(program.display().to_string());
            ui.horizontal_wrapped(|ui| {
                if ui.button(tr!("Sign in")).on_hover_text(tr!("Opens the app in a terminal: sign in there with your own plan, then close it.")).clicked()
                    && let Err(e) = crate::assistant_cli::sign_in(&program, p.id)
                {
                    a.notice = Some((e, true));
                }
                match versions.as_ref().and_then(|v| v.update().map(|(x, y)| (x.to_string(), y.to_string()))) {
                    Some((_, newest)) if can_install => {
                        if ui.add_enabled(!installing, Button::new(tr!("Update to {version}", version = newest))).clicked() {
                            a.install_app(&ctx);
                        }
                    }
                    _ => {
                        if ui.button(tr!("Check again")).clicked() {
                            a.versions.remove(p.id);
                            a.fetch_models(&ctx);
                        }
                    }
                }
                if installing || a.version_job.is_some() {
                    ui.spinner();
                }
            });
            ui.label(text(Type::Caption, tr!("Uses your own subscription through the app. Sign in once in the window Sign in opens; AniCraft never sees your password. Each person who uses AniCraft signs in with their own plan.")));
        }
        None => {
            ui.label(text(Type::Label, tr!("{app} isn't installed yet.", app = p.base_url)).color(T.danger));
            if can_install {
                ui.horizontal_wrapped(|ui| {
                    if ui.add_enabled(!installing, Button::new(tr!("Install {app}", app = p.base_url))).on_hover_text(tr!("Installs it with AniCraft's own Node.js, into AniCraft's settings folder. Needs the internet this once.")).clicked() {
                        a.install_app(&ctx);
                    }
                    if installing {
                        ui.spinner();
                    }
                });
                ui.label(text(Type::Caption, tr!("Installs into AniCraft's own folder (no Node.js or npm needed on this computer). Needs the internet once.")));
            } else {
                ui.label(text(Type::Caption, tr!("This copy of AniCraft has no AI runtime and Node.js isn't installed. Install Node.js, then this command, and press Check again:")));
                ui.horizontal_wrapped(|ui| {
                    ui.add(egui::Label::new(text(Type::Path, info.install)).wrap());
                    if icon_button(ui, tr!("Copy the install command"), None, Icon::Copy).clicked() {
                        ui.ctx().copy_text(info.install.to_string());
                    }
                });
                ui.horizontal_wrapped(|ui| {
                    if ui.button(tr!("Check again")).clicked() {
                        a.versions.remove(p.id);
                        a.fetch_models(&ctx);
                    }
                    ui.hyperlink_to(tr!("How to install"), p.key_page);
                });
            }
        }
    }
}

/// The picked model's check, under the message box.
fn model_status(a: &Assistant, ui: &mut egui::Ui) {
    let checking = a.checking.as_ref().is_some_and(|(k, _)| *k == a.check_key());
    if checking {
        ui.spinner().on_hover_text(tr!("Checking that this model works with AniCraft…"));
    } else {
        match a.check() {
            Some(Ok(())) => {
                ui.label(text(Type::Caption, "✓").color(T.ok)).on_hover_text(tr!("This model works with AniCraft's tools."));
            }
            Some(Err(e)) => {
                ui.label(text(Type::Caption, "✗").color(T.danger)).on_hover_text(tr!("This model can't be used here: {reason}", reason = short(e)));
            }
            None => {}
        }
    }
}

/// The model menu under the message box: the recommended models first, each marked once it
/// has been checked.
fn model_menu(a: &mut Assistant, ui: &mut egui::Ui, busy: bool) {
    let p = a.prov();
    let current = a.model();
    let mark = |m: &str| match a.checks.get(&format!("{}|{m}", p.id)) {
        Some(Ok(())) => format!("✓ {m}"),
        Some(Err(_)) => format!("✗ {m}"),
        None => m.to_string(),
    };
    let shown = if current.is_empty() { tr!("Pick a model").to_string() } else { current.clone() };
    let display = if current.is_empty() { tr!("Pick a model").to_string() } else if current.chars().count() > 10 { short_name(&current, 10) } else { current.clone() };
    let mut pick = current.clone();
    let recommended = net::recommended(&a.models);
    // As wide as the row leaves (the Send button, paste, attach, and check mark need room), up to 90.
    let width = (ui.available_width() - 80.0).clamp(36.0, 90.0);
    ui.add_enabled_ui(!busy, |ui| {
        egui::ComboBox::from_id_salt("ai_model")
            .selected_text(text(Type::Caption, display))
            .width(width)
            .height(420.0)
            .show_ui(ui, |ui| {
                if a.models.is_empty() {
                    ui.label(text(Type::Caption, tr!("Open the settings (the sliders) and press Fetch models.")));
                }
                if !recommended.is_empty() {
                    ui.label(text(Type::Caption, tr!("Recommended")));
                    for m in &recommended {
                        ui.selectable_value(&mut pick, m.clone(), mark(m));
                    }
                    ui.separator();
                    ui.label(text(Type::Caption, tr!("All models")));
                }
                for m in a.models.iter().filter(|m| !recommended.contains(m)) {
                    ui.selectable_value(&mut pick, m.clone(), mark(m));
                }
            })
            .response
            .on_hover_text(&shown)
            .set_name(tr!("Model"));
    });
    if pick != current {
        a.settings.models.insert(p.id.to_string(), pick);
        a.save_settings();
    }
    model_status(a, ui);
}

/// A round button: Send, or Stop while the assistant works.
fn round_button(ui: &mut egui::Ui, icon: Icon, tip: &str, enabled: bool) -> egui::Response {
    let size = crate::theme::TARGET + 4.0;
    let (rect, resp) = ui.allocate_exact_size(vec2(size, size), if enabled { egui::Sense::click() } else { egui::Sense::hover() });
    let c = rect.center();
    let fill = if !enabled {
        T.header
    } else if resp.hovered() {
        T.accent_dim
    } else {
        T.accent
    };
    ui.painter().circle_filled(c, size / 2.0, fill);
    if resp.has_focus() {
        ui.painter().circle_stroke(c, size / 2.0 + 2.0, egui::Stroke::new(2.0, T.accent_text));
    }
    crate::icons::paint(ui.painter(), egui::Rect::from_center_size(c, vec2(18.0, 18.0)), icon, if enabled { T.on_fill } else { T.text_faint });
    crate::a11y::control(ui, &resp, egui::Role::Button, tip, None);
    resp.on_hover_text(tip)
}

/// The message box: attached pictures, what to ask, and a row of picture buttons, the model and
/// Send (Stop while working).
fn composer(a: &mut Assistant, ui: &mut egui::Ui, ctx: &egui::Context, busy: bool, send: &mut bool, frame_now: &mut bool, hint: &str) {
    egui::Frame::NONE.fill(T.field).stroke(egui::Stroke::new(1.0, T.border)).corner_radius(T.rc() * 3.0).inner_margin(egui::Margin::symmetric(8, 6)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        if !a.attached.is_empty() {
            let mut remove = None;
            ui.horizontal_wrapped(|ui| {
                for (i, pic) in a.attached.iter().enumerate() {
                    egui::Frame::NONE.fill(T.header).corner_radius(T.rc()).inner_margin(egui::Margin::symmetric(6, 2)).show(ui, |ui| {
                        ui.horizontal(|ui| {
                            let (r, _) = ui.allocate_exact_size(vec2(14.0, 14.0), egui::Sense::hover());
                            crate::icons::paint(ui.painter(), r, Icon::Image, T.icon);
                            ui.label(text(Type::Caption, short_name(&pic.name, 22))).on_hover_text(pic.name.as_str());
                            if icon_button(ui, &tr!("Remove {name}", name = pic.name), None, Icon::Trash).clicked() {
                                remove = Some(i);
                            }
                        });
                    });
                }
            });
            if let Some(i) = remove {
                a.attached.remove(i);
            }
        }
        // What the message carries: the layer and the selection.
        ui.horizontal(|ui| {
            let (r, _) = ui.allocate_exact_size(vec2(13.0, 13.0), egui::Sense::hover());
            crate::icons::paint(ui.painter(), r, Icon::Layer, T.icon);
            ui.add(egui::Label::new(text(Type::Caption, hint)).truncate())
                .on_hover_text(tr!("Sent with your message: the AI knows this layer and what you have selected, so you can say \"make this red\" or \"check it\"."));
        });
        let input_id = Id::unique("ai_input");
        let has_focus = ui.memory(|m| m.has_focus(input_id));
        *send |= has_focus && ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Enter));
        if has_focus && ui.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::V) || i.consume_key(Modifiers::CTRL, Key::V)) {
            if let Some(text) = crate::platform::clipboard_text() {
                a.input.push_str(&text);
            }
        }
        if has_focus && ui.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::C) || i.consume_key(Modifiers::CTRL, Key::C)) {
            if !a.input.is_empty() {
                ui.ctx().copy_text(a.input.clone());
            }
        }
        let hint = tr!("Ask {app} to draw or animate…", app = crate::i18n::t(a.prov().short));
        let input_rows = a.input.lines().count().clamp(2, 6);
        let max_input_h = (input_rows as f32 * 18.0 + 8.0).min(110.0);
        let edit = egui::ScrollArea::vertical()
            .id_salt("ai_input_scroll")
            .max_height(max_input_h)
            .auto_shrink([false, true])
            .show(ui, |ui| {
                ui.add(TextEdit::multiline(&mut a.input).id(input_id).frame(egui::Frame::NONE).hint_text(hint).desired_rows(2).desired_width(f32::INFINITY))
            })
            .inner;
        edit.set_name(tr!("Message to the assistant"));
        edit.context_menu(|ui| {
            if ui.button(tr!("Paste")).clicked() {
                if let Some(clip) = crate::platform::clipboard_text() {
                    a.input.push_str(&clip);
                }
                ui.close();
            }
            if ui.add_enabled(!a.input.is_empty(), egui::Button::new(tr!("Copy"))).clicked() {
                ui.ctx().copy_text(a.input.clone());
                ui.close();
            }
            if ui.add_enabled(!a.input.is_empty(), egui::Button::new(tr!("Cut"))).clicked() {
                ui.ctx().copy_text(std::mem::take(&mut a.input));
                ui.close();
            }
            if ui.add_enabled(!a.input.is_empty(), egui::Button::new(tr!("Clear"))).clicked() {
                a.input.clear();
                ui.close();
            }
        });
        ui.horizontal(|ui| {
            let pictures = a.prov().pictures || a.prov().protocol == Protocol::App;
            let tip = if pictures { tr!("Attach a picture or the current frame") } else { tr!("This service is sent text only: no pictures") };
            let attach = ui.add_enabled_ui(pictures && !busy, |ui| icon_button(ui, tip, None, Icon::Plus)).inner;
            egui::Popup::menu(&attach).show(|ui| {
                if ui.button(tr!("Picture file…")).clicked() {
                    a.pick_image(ctx);
                }
                if ui.button(tr!("The current frame")).clicked() {
                    *frame_now = true;
                }
            });
            let paste_btn = ui.add_enabled_ui(!busy, |ui| icon_button(ui, tr!("Paste from clipboard"), None, Icon::Copy)).inner;
            if paste_btn.clicked() {
                if let Some(clip) = crate::platform::clipboard_text() {
                    if a.input.is_empty() {
                        a.input = clip;
                    } else {
                        a.input.push('\n');
                        a.input.push_str(&clip);
                    }
                }
            }
            // From the right: Send (or Stop), then the model in the room that is left.
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if busy {
                    if round_button(ui, Icon::Stop, tr!("Stop"), true).clicked() {
                        a.stop();
                    }
                } else {
                    let can = !a.input.trim().is_empty();
                    if round_button(ui, Icon::Send, tr!("Send (Enter)"), can).clicked() && can {
                        *send = true;
                    }
                }
                model_menu(a, ui, busy);
            });
        });
    });
}

/// The earlier chats: click one to open it, the bin deletes it.
fn history_list(a: &mut Assistant, ui: &mut egui::Ui, height: f32) {
    let mut open = None;
    let mut delete = None;
    egui::ScrollArea::vertical().id_salt("ai_history").max_height(height).min_scrolled_height(height).auto_shrink([false, false]).show(ui, |ui| {
        if a.history.is_empty() {
            ui.label(text(Type::Caption, tr!("No earlier chats yet. Each chat is kept here once the AI has answered.")));
        }
        for (id, title) in &a.history {
            ui.horizontal(|ui| {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if icon_button(ui, &tr!("Delete \"{title}\"", title = title), None, Icon::Trash).clicked() {
                        delete = Some(id.clone());
                    }
                    let current = a.chat_id.as_deref() == Some(id.as_str());
                    ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                        if ui.selectable_label(current, text(Type::Body, title.as_str())).clicked() {
                            open = Some(id.clone());
                        }
                    });
                });
            });
        }
    });
    if let Some(id) = open {
        a.open_chat(&id);
    }
    if let Some(id) = delete {
        a.delete_chat(&id);
    }
}

/// Before the first message: what the assistant can do, with ideas to start from.
fn empty_state(a: &mut Assistant, ui: &mut egui::Ui, send: &mut bool) {
    let p = a.prov();
    if p.protocol == Protocol::App {
        let installed = crate::assistant_cli::find(p.base_url).is_some();
        let signed = crate::assistant_cli::signed_in(p.id) != crate::assistant_cli::SignIn::No;
        if !installed || !signed {
            sign_in_card(a, ui, p, installed);
            return;
        }
    }
    ui.add_space(28.0);
    ui.vertical_centered(|ui| {
        let (r, _) = ui.allocate_exact_size(vec2(40.0, 40.0), egui::Sense::hover());
        crate::icons::paint(ui.painter(), r, Icon::Assistant, T.accent_text);
        ui.add_space(6.0);
        ui.label(text(Type::Title, tr!("What should we make?")));
        ui.label(text(Type::Caption, tr!("The AI sees your layers, frame and selection, and every change it makes is one Ctrl+Z.")));
        ui.add_space(10.0);
        for idea in [tr!("Draw a red ball on the left and make it bounce to the right over 24 frames"), tr!("Add a sunset sky behind everything"), tr!("Describe what is on this frame")] {
            if ui.add(Button::new(text(Type::Body, idea)).wrap()).clicked() {
                a.input = idea.to_string();
                *send = true;
            }
            ui.add_space(4.0);
        }
    });
}

/// The conversation: your messages in bubbles on the right, the AI's answers on the left with
/// what it did folded under them.
/// An answer's header: the service's icon, in its colour, and its short name.
fn answer_header(ui: &mut egui::Ui, p: &'static Provider) {
    ui.horizontal(|ui| {
        let (icon, tint) = service_look(p.id);
        let (r, _) = ui.allocate_exact_size(vec2(16.0, 16.0), egui::Sense::hover());
        crate::icons::paint(ui.painter(), r, icon, tint);
        ui.label(text(Type::Label, crate::i18n::t(p.short)).strong());
    });
}

/// What the assistant is doing, as chat apps show it: the words with dots that come and go and
/// a gentle pulse, and the seconds so far ("Thinking… 12s").
fn working_label(ui: &mut egui::Ui, what: &str, since: Option<std::time::Instant>) {
    let t = ui.input(|i| i.time);
    let dots = ".".repeat(((t * 2.5) as usize) % 4);
    let pulse = 0.6 + 0.4 * (((t * 3.0).sin() * 0.5 + 0.5) as f32);
    let secs = since.map(|s| s.elapsed().as_secs()).unwrap_or(0);
    let line = if secs > 0 { format!("{what}{dots:<3} {secs}s") } else { format!("{what}{dots}") };
    ui.label(text(Type::Caption, line).color(T.text_dim.gamma_multiply(pulse)));
    ui.ctx().request_repaint_after(std::time::Duration::from_millis(120));
}

/// Shows what the assistant is doing, with an expandable log of live steps.
fn show_working_progress(ui: &mut egui::Ui, what: &str, since: Option<std::time::Instant>, log: &Arc<std::sync::Mutex<Vec<String>>>) {
    working_label(ui, what, since);
    if let Ok(entries) = log.lock() {
        if !entries.is_empty() {
            ui.add_space(4.0);
            let count = entries.len();
            egui::CollapsingHeader::new(text(Type::Caption, tr!("Live activity ({n})", n = count)))
                .id_salt("assistant_live_working_log")
                .default_open(true)
                .show(ui, |ui| {
                    egui::Frame::NONE
                        .fill(T.header)
                        .corner_radius(T.rc())
                        .inner_margin(egui::Margin::symmetric(8, 6))
                        .show(ui, |ui| {
                            egui::ScrollArea::vertical().max_height(140.0).stick_to_bottom(true).show(ui, |ui| {
                                for line in entries.iter() {
                                    ui.label(text(Type::Caption, format!("• {line}")).color(T.text_dim));
                                }
                            });
                        });
                });
        }
    }
}

/// A token count as people read it: 1,234.
fn thousands(n: u64) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// The tokens an answer used, for the line under it.
fn usage_line(u: Usage) -> String {
    if u.input + u.output == 0 {
        return tr!("{count} tokens", count = thousands(u.total));
    }
    if u.thinking > 0 {
        tr!("{input} in · {output} out ({thinking} thinking)", input = thousands(u.input), output = thousands(u.output), thinking = thousands(u.thinking))
    } else {
        tr!("{input} in · {output} out", input = thousands(u.input), output = thousands(u.output))
    }
}

/// One thing the conversation shows: a message of yours, the AI's whole answer to it (every
/// round of tools and text, under one header), or a problem.
enum Block<'a> {
    Mine(&'a str, &'a [Picture]),
    Answer { texts: Vec<&'a str>, calls: Vec<&'a Call>, failed: Vec<&'a ToolOut>, usage: Option<Usage> },
    Problem(&'a str),
}

/// The turns grouped as they are shown: the model's rounds between two of your messages make
/// one answer.
fn blocks(turns: &[Turn]) -> Vec<Block<'_>> {
    let mut out: Vec<Block> = Vec::new();
    for t in turns {
        match t {
            Turn::User { text: said, pictures, .. } => out.push(Block::Mine(said, pictures)),
            Turn::Note(said) => out.push(Block::Problem(said)),
            Turn::Assistant { text: said, calls, usage: used, .. } => {
                if !matches!(out.last(), Some(Block::Answer { .. })) {
                    out.push(Block::Answer { texts: Vec::new(), calls: Vec::new(), failed: Vec::new(), usage: None });
                }
                if let Some(Block::Answer { texts, calls: all, usage, .. }) = out.last_mut() {
                    if let Some(u) = used {
                        *usage = Some(usage.unwrap_or_default().add(*u));
                    }
                    if !said.trim().is_empty() {
                        texts.push(said.trim());
                    }
                    all.extend(calls.iter());
                }
            }
            Turn::Results(outs) => {
                if let Some(Block::Answer { failed, .. }) = out.last_mut() {
                    failed.extend(outs.iter().filter(|o| o.is_error));
                }
            }
        }
    }
    out
}

/// Room left on the right of the conversation for its scroll bar.
const SCROLL_GAP: f32 = 12.0;

/// A file name cut to `most` characters, keeping its start and its end (with the extension) so
/// it stays recognisable: "qX_R0OY72J…sp0.png".
fn short_name(name: &str, most: usize) -> String {
    let chars: Vec<char> = name.chars().collect();
    if chars.len() <= most {
        return name.to_string();
    }
    let tail = (most / 3).max(4);
    let head = most.saturating_sub(tail + 1).max(1);
    let mut out: String = chars[..head].iter().collect();
    out.push('\u{2026}');
    out.extend(&chars[chars.len() - tail..]);
    out
}

/// The conversation: your messages in bubbles on the right; each answer on the left under one
/// header, with what it did folded into one line above its text.
fn conversation(a: &mut Assistant, ui: &mut egui::Ui, height: f32, send: &mut bool) {
    egui::ScrollArea::vertical().id_salt("ai_conversation").max_height(height).min_scrolled_height(height).stick_to_bottom(true).auto_shrink([false, false]).show(ui, |ui| {
        if a.turns.is_empty() {
            empty_state(a, ui, send);
            return;
        }
        // Everything keeps clear of the scroll bar on the right.
        let width = (ui.available_width() - SCROLL_GAP).max(80.0);
        ui.set_max_width(width);
        let busy = a.busy();
        let mut retry = false;
        let mut undo = false;
        let shown = blocks(&a.turns);
        let last = shown.len().saturating_sub(1);
        for (i, b) in shown.iter().enumerate() {
            match b {
                Block::Mine(said, pictures) => {
                    ui.add_space(10.0);
                    // Never wider than the panel: the text wraps
                    // inside the bubble and a long file name is shortened in the middle.
                    let most = (width * 0.85 - 24.0).max(60.0);
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| {
                        egui::Frame::NONE.fill(T.header).corner_radius(T.rc() * 3.0).inner_margin(egui::Margin::symmetric(12, 8)).show(ui, |ui| {
                            ui.set_max_width(most);
                            ui.vertical(|ui| {
                                ui.set_max_width(most);
                                for pic in pictures.iter() {
                                    ui.horizontal(|ui| {
                                        let (r, _) = ui.allocate_exact_size(vec2(14.0, 14.0), egui::Sense::hover());
                                        crate::icons::paint(ui.painter(), r, Icon::Image, T.icon);
                                        ui.add(egui::Label::new(text(Type::Caption, short_name(&pic.name, 26))).truncate()).on_hover_text(pic.name.as_str());
                                    });
                                }
                                ui.horizontal(|ui| {
                                    ui.add(egui::Label::new(text(Type::Body, *said)).wrap().selectable(true));
                                    if icon_button(ui, tr!("Copy"), None, Icon::Copy).clicked() {
                                        ui.ctx().copy_text(said.to_string());
                                    }
                                });
                            });
                        });
                    });
                }
                Block::Answer { texts, calls, failed, usage } => {
                    ui.add_space(10.0);
                    answer_header(ui, a.prov());
                    if !calls.is_empty() {
                        let steps: usize = calls.iter().map(|c| c.args.get("steps").and_then(Value::as_array).map_or(1, Vec::len)).sum();
                        let title = if failed.is_empty() { trn!("Ran {n} step", "Ran {n} steps", steps) } else { trn!("Ran {n} step (one didn't work)", "Ran {n} steps (one didn't work)", steps) };
                        egui::CollapsingHeader::new(text(Type::Caption, title)).id_salt(("ai_tools", i)).show(ui, |ui| {
                            for c in calls {
                                ui.label(text(Type::Caption, describe(c)));
                            }
                            for o in failed {
                                ui.label(text(Type::Caption, tr!("✗ {reason}", reason = short(&o.text))).color(T.danger));
                            }
                        });
                    }
                    for said in texts {
                        rich(ui, said);
                    }
                    // Still working on this answer: say so under it, not as another answer.
                    let working = busy && i == last;
                    if working {
                        show_working_progress(ui, if a.queue.is_empty() { tr!("Thinking") } else { tr!("Working on your document") }, a.started, &a.live_log);
                    }
                    if !texts.is_empty() || !calls.is_empty() || usage.is_some() {
                        ui.horizontal(|ui| {
                            if !texts.is_empty() && icon_button(ui, tr!("Copy this answer"), None, Icon::Copy).clicked() {
                                ui.ctx().copy_text(texts.join("\n\n"));
                            }
                            // The last answer: ask again, or take back its last change.
                            if i == last && !working {
                                if icon_button(ui, tr!("Ask again"), None, Icon::Loop).clicked() {
                                    retry = true;
                                }
                                if !calls.is_empty() && ui.add(egui::Button::new(text(Type::Caption, tr!("Undo"))).frame(false)).on_hover_text(tr!("Undo the last change (Ctrl+Z); press again for the ones before it")).clicked() {
                                    undo = true;
                                }
                            }
                            // The tokens this answer used, all its rounds together.
                            if let Some(u) = usage.filter(|u| u.all() > 0) {
                                ui.label(text(Type::Caption, usage_line(u)).color(T.text_dim)).on_hover_text(tr!("Tokens this answer used: read (your message, the document and the conversation), written, and spent thinking when the service counts them apart."));
                            }
                        });
                    }
                }
                Block::Problem(said) => {
                    ui.add_space(10.0);
                    ui.label(text(Type::Body, tr!("⚠ {message}", message = said)).color(T.danger));
                    ui.label(text(Type::Caption, tr!("Pick another model or check the key in the settings, then send again.")));
                }
            }
        }
        let last_question = a.turns.iter().rev().find_map(|t| if let Turn::User { text, .. } = t { Some(text.clone()) } else { None });
        let waiting_first = busy && !matches!(shown.last(), Some(Block::Answer { .. }));
        drop(shown);
        if retry && let Some(q) = last_question {
            a.input = q;
            *send = true;
        }
        if undo {
            a.undo_now = true;
        }
        // Waiting for the first round of an answer: the header, then Thinking.
        if waiting_first {
            let started = a.started;
            ui.add_space(10.0);
            answer_header(ui, a.prov());
            show_working_progress(ui, tr!("Thinking"), started, &a.live_log);
        }
    });
}

/// An answer's text, with the little Markdown models use: headings, bullets, **bold**,
/// `code` and code blocks.
fn rich(ui: &mut egui::Ui, s: &str) {
    let strong = ui.visuals().strong_text_color();
    let mut in_code = false;
    for line in s.lines() {
        let t = line.trim_end();
        let lead = t.trim_start();
        if lead.starts_with("```") {
            in_code = !in_code;
            continue;
        }
        if in_code {
            ui.add(egui::Label::new(text(Type::Path, t)).selectable(true));
            continue;
        }
        if lead.is_empty() {
            ui.add_space(4.0);
            continue;
        }
        let (bullet, body, role) = if let Some(h) = lead.strip_prefix("### ").or_else(|| lead.strip_prefix("## ")).or_else(|| lead.strip_prefix("# ")) {
            (false, h, Type::Heading)
        } else if let Some(b) = lead.strip_prefix("- ").or_else(|| lead.strip_prefix("* ")) {
            (true, b, Type::Body)
        } else {
            (false, t, Type::Body)
        };
        let base = if role == Type::Heading { strong } else { crate::theme::color(role) };
        let fmt = |color: egui::Color32, role: Type| egui::TextFormat { font_id: crate::theme::font(role), color, ..Default::default() };
        let mut job = egui::text::LayoutJob::default();
        job.wrap.max_width = ui.available_width();
        if bullet {
            job.append("•  ", 0.0, fmt(base, role));
        }
        for (i, seg) in body.split("**").enumerate() {
            if seg.is_empty() {
                continue;
            }
            if i % 2 == 1 {
                job.append(seg, 0.0, fmt(strong, role));
                continue;
            }
            for (j, part) in seg.split('`').enumerate() {
                if part.is_empty() {
                    continue;
                }
                if j % 2 == 1 {
                    job.append(part, 0.0, fmt(T.accent_text, Type::Data));
                } else {
                    job.append(part, 0.0, fmt(base, role));
                }
            }
        }
        ui.add(egui::Label::new(job).selectable(true));
    }
}

#[cfg(test)]
mod tests {
    use super::{Picture, Turn, latest_pictures, short_name};

    /// A reply without a picture ("option 2") still carries the picture attached before it.
    #[test]
    fn a_follow_up_keeps_the_picture_attached_before() {
        let pic = Picture { name: "boy.jpg".into(), mime: "image/jpeg".into(), data: "QUJD".into() };
        let user = |text: &str, pictures: Vec<Picture>| Turn::User { text: text.into(), context: String::new(), pictures };
        let turns = vec![user("draw this", vec![pic.clone()]), user("option 2", vec![])];
        assert_eq!(latest_pictures(&turns).iter().map(|p| p.name.as_str()).collect::<Vec<_>>(), ["boy.jpg"]);
        assert!(latest_pictures(&[user("hi", vec![])]).is_empty());
    }

    #[test]
    fn long_file_names_are_shortened_in_the_middle() {
        assert_eq!(short_name("ball.png", 22), "ball.png");
        let long = "qX_R0OY72J3jn38-bwiNUlOytbj5NJ-9UDF6sp0.png";
        let short = short_name(long, 22);
        assert_eq!(short.chars().count(), 22);
        assert!(short.starts_with("qX_R0OY72J") && short.ends_with(".png") && short.contains('\u{2026}'));
    }
}
