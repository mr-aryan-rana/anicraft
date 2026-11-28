# AniCraft AI Assistant (branch `feat/ai-assistant`)

By **Aryan Rana**. This branch adds an **AI Assistant** to AniCraft: a chat panel where you ask
an AI, in your own words, to draw, animate or change the open document — "draw a red ball on the
left and make it bounce to the right over 24 frames" — and it does it on the stage, live.

Every change the AI makes goes through AniCraft's own commands, so each one is an ordinary
**undo step (Ctrl+Z)** and stays inside the document's folder. The rest of AniCraft is unchanged.

Technical notes for developers: [`docs/assistant.md`](docs/assistant.md).

---

## What it does

- **Chat panel that docks like any other panel** — Commands › AI Assistant, **Ctrl+Alt+I**, or
  the floating dock on the stage. Drag its tab to dock it left or right, tab it with other
  panels, or float it.
- **Floating dock** on the stage when the panel is closed: Claude, ChatGPT, Gemini and More
  icons, each with a status dot; drag it anywhere by its grip (it remembers where).
- **Many AI services**, each with its own chat, switched by its icon at the top:

  | Service | How it signs in |
  |---|---|
  | **Claude** (Claude Code) | your Claude Pro/Max plan, signed in inside Claude Code |
  | **ChatGPT** (Codex) | your ChatGPT Plus/Pro plan, signed in inside Codex |
  | **Gemini** (Antigravity) | your Google account, signed in inside Antigravity (no key) |
  | **More**: OpenAI, Anthropic, Gemini API, NVIDIA, OpenRouter, Groq, Other | an API key each |
  | **More**: Ollama | open-source models on your own computer, free, no key |

- **Knows what you are working on** — every message carries the stage, scene, frame, layers
  and **exactly what is selected** (each item's kind, colours, text, position and size), so
  "make this red" or "check it" needs no explaining. A chip above the message box shows it.
- **Pictures** — attach an image file or the current frame (+ button).
- **Answers like ChatGPT and Claude** — your messages in bubbles, the AI's reply with bold,
  bullets and code, its steps folded into "Ran 4 steps ›", Copy, Ask again and Undo under the
  last answer, **tokens used** (in / out / thinking), and a "Thinking… 12s" indicator.
- **History** of earlier chats (open or delete them), **New chat**, and **AI extensions**: a
  page of cards to install, update and sign in to each service.
- **Model picker** with recommended models first; each model is checked once (✓ / ✗) so a
  model that can't be used here is caught before you write.
- **Keys** are kept as Windows user environment variables (`OPENAI_API_KEY`, `GEMINI_API_KEY`,
  …), so they stay after a restart until you press Remove key. Sent only to their own service.
- **Nothing to install by hand** — `scripts/fetch-ai-runtime.ps1` bundles Node.js, npm and
  Codex in the installer; Claude Code installs on first use with that npm; updates are offered.
- **Brings your picture to life** — attach a character picture and ask to animate it: the AI
  traces the picture itself (Trace Bitmap, with a plain background cleared first), so it looks
  exactly like yours, cuts it into arms and legs that turn at their joints, fits it to the
  stage and poses a walk cycle on keyframes. After each stage it is shown the frame to check
  and correct its work. Drawings from scratch get more thinking time and the same checks.
- **Tool cursors** on the stage — each drawing tool shows a precise cross with its own icon
  (pen, brush, bucket, eraser, eyedropper…), black on a white outline so it shows on any colour.

## How to use it

1. Open AniCraft and click the floating dock, or press **Ctrl+Alt+I**.
2. Pick a service at the top. For Claude / ChatGPT / Gemini, use ⋯ › AI extensions to install
   and **Sign in** once (a terminal opens; sign in there with your own plan). For an API
   service, paste its key in the settings (sliders).
3. Select something on the stage if you like, type what you want, press **Enter**.
4. Every change is one **Ctrl+Z**.

## Safety

- The AI only acts through AniCraft's commands: undoable, checked, and limited to files in
  the document's folder.
- Claude Code, Codex and Antigravity run in an empty folder of their own with their safety
  settings on (Codex read-only, Antigravity sandboxed); they answer with steps that AniCraft
  runs itself, so they can't change anything else on the computer.
- Each person who uses AniCraft signs in with their **own** subscription or key.

---

## What was fixed along the way

| Problem | Fix |
|---|---|
| "No such host is known (os error 11001)" on a moment without network | Requests retry by themselves (after 1 s, then 2 s) and say plainly "check your internet connection" |
| Gemini model `antigravity-preview` / `gemini-omni` answered 400 | Non-chat models are hidden; a good chat model is picked first; each model is checked before use |
| Gemini's follow-up turns failed after a tool call | The model's own message (with Gemini's thought signature) is sent back unchanged |
| Google ended Google-account sign-in for Gemini CLI | Gemini now runs through **Antigravity** on your Google account; Gemini CLI removed |
| Codex: "Failed to open last message file … path contains a reparse point" | Codex's answer is read from its output; it no longer writes that file |
| Answers from Claude Code / Codex / Antigravity were slow | The command list sent with each message went from ~145,000 to under 60,000 characters, a shorter document summary, low reasoning effort |
| Paste didn't work in the key field; the key was "lost" | A **Paste** button and **Show key**; keys saved as user environment variables |
| Too many terminal windows opened | The tests clicked Sign in; in tests no program, terminal or file dialog starts any more |
| Drawing-tool cursor was a thin white "+" that vanished on the white stage | Tool-shaped cursors with a precise cross, black on white |
| UI: top bar split over two rows, buttons cut off, error text below the window, repeated "AI Assistant" headers, chat pills | One compact row; errors shown in the conversation; one header per answer; one chat per service switched by its icon |
| Build failed: paths longer than 260 characters on Windows | Builds and the AI runtime use short folders; the runtime script checks Node.js unpacked whole |

## Notes and limits

- **Bending lines** (original AniCraft): drag the middle of a line with the Selection tool to
  curve it; **Ctrl + drag** makes a corner. It works on lines drawn with **Object Drawing off
  (J)** that aren't selected when the drag starts.
- Antigravity and the "your own plan" apps start a full agent each message, so they are slower
  than an API service. For the fastest answers use an API service such as Gemini (free tier).
- Claude Code can't be bundled in the installer (Anthropic's licence); AniCraft installs it on
  first use. Antigravity installs from Google's own installer.
- A shortcut list of the whole app: Help › Keyboard Shortcuts, or
  [`docs/guide/reference/shortcuts.md`](docs/guide/reference/shortcuts.md).

## Files

| File | What it is |
|---|---|
| `src/assistant.rs` | The panel: service bar, chats, history, extensions, message box, floating dock |
| `src/assistant_net.rs` | API services (requests, tools, model lists, retry, token usage) |
| `src/assistant_cli.rs` | Claude Code, Codex, Antigravity: runtime, install, update, sign-in, run |
| `src/assistant_keys.rs` | Keys (user environment variables) and `assistant.json` |
| `crates/engine/src/assistant.rs` | The list of services; the `view.assistant` command |
| `src/stage.rs` | Tool cursors (`tool_cursor`) |
| `assets/icons/anicraft-*.svg` | The assistant's and services' own icons |
| `scripts/fetch-ai-runtime.ps1`, `packaging/windows/*` | Node.js, npm and Codex bundled in the installer |
| `docs/assistant.md` | How it all works |
