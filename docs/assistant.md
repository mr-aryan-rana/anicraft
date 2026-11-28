# AI Assistant (Commands › AI Assistant, Ctrl+Alt+I)

A chat window in the desktop app: ask an AI service, in your own words, to draw, animate or
change the open document ("draw a red ball on the left and make it bounce to the right over 24
frames"). The model gets the same five tools as the MCP server (`docs/mcp.md`) and they run on
the window's own document, so every change is an ordinary command: one undo step, held back
while you are dragging, refused without `"confirm": true` where it would lose work.

## Services

| Service | Address | Key |
|---|---|---|
| OpenAI (ChatGPT) | `https://api.openai.com/v1` | platform.openai.com |
| Anthropic (Claude) | `https://api.anthropic.com/v1` | console.anthropic.com |
| Google Gemini | `https://generativelanguage.googleapis.com/v1beta/openai` | aistudio.google.com (free tier) |
| NVIDIA | `https://integrate.api.nvidia.com/v1` | build.nvidia.com (free credits) |
| OpenRouter | `https://openrouter.ai/api/v1` | openrouter.ai (has free models) |
| Groq | `https://api.groq.com/openai/v1` | console.groq.com (free tier) |
| Ollama | `http://localhost:11434/v1` | none: runs on this computer, free |
| Other | any OpenAI-compatible address (LM Studio, vLLM, Together, DeepSeek…) | if it needs one |

The table is `anicraft_engine::assistant::PROVIDERS`; `view.assistant` lists it headless. Every
service but Anthropic is spoken to in OpenAI's chat-completions shape; Anthropic in its own
messages shape (`src/assistant_net.rs`). After you pick a service and save its key, the window
fetches the service's models (`GET /models`) and you pick one; you can also type a model id.

Pick a model that supports tool (function) calling: without it the model can only talk.

## Where things are kept

* **Keys** are environment variables with the names AI tools share: `OPENAI_API_KEY`,
  `ANTHROPIC_API_KEY`, `GEMINI_API_KEY`, `NVIDIA_API_KEY`, `OPENROUTER_API_KEY`, `GROQ_API_KEY`,
  and `ANICRAFT_CUSTOM_API_KEY` for Other. On Windows, Save key writes your user environment
  (`HKEY_CURRENT_USER\Environment`), so the key stays after AniCraft closes and the computer
  restarts; a key already set there or in AniCraft's own environment is used as it is. On macOS
  and Linux, where a user environment can't be written for good, Save key uses the Keychain or
  the Secret Service (`keyring`). Remove key deletes it from both. AniCraft never writes a key to a
  document, the preferences or a log, and sends it only in the request header to the service it
  belongs to (`src/assistant_keys.rs`). The key field has a Paste button, as text fields have no
  right-click menu.
* **Choices** (the service, the model per service, an Other address) go to `assistant.json` in the
  settings folder. Never a key.
* **Files**: the assistant's commands read and write only in the document's folder, or the
  settings folder's `Assistant files` while the document is unsaved (an automation root, ADR 0124).

## Pictures

OpenAI, Anthropic, Gemini and OpenRouter models are shown the frames `anicraft_render` returns.
NVIDIA, Groq, Ollama and Other are sent text only, as many of their models take no pictures; the
assistant then works from `anicraft_document`.

## Code

* `crates/engine/src/assistant.rs`: the services (data only; the engine makes no requests).
* `src/assistant_net.rs`: model lists and chat requests, on a thread of their own.
* `src/assistant_keys.rs`: the credential store and `assistant.json`.
* `src/assistant.rs`: the window; it runs the tools at the start of a frame through
  `remote::Live`, as the live control port does.

`cargo run -- --open assistant --screenshot x.png` shows the window.

## Your own plan: Claude Code, Codex, Antigravity

Three more services use an AI app signed in with the person's own subscription instead of a key:
Claude Code (a Claude plan), Codex (a ChatGPT plan) and Antigravity (a Google account: Gemini and more models, no key). AniCraft
never sees the sign-in: Sign in opens the app in a terminal, where the person signs in once, as
in a code editor. Each person who uses AniCraft signs in with their own plan.

Each message runs the app once, without a window, in the settings folder's `Assistant app`
(empty of the person's files), with the message on its standard input: what it may do,
AniCraft's commands, the document now and the conversation. It answers in words and one
`anicraft-steps` block (a JSON list of `{command, params}`), which AniCraft runs itself through
`anicraft_run_script`: every edit is an undo step, inside the automation roots. When a step
fails, the app is told why and may send corrected steps (three rounds at most). The app gets no
tool of AniCraft's and keeps its own safety settings (Codex `--sandbox read-only`; Claude Code
`-p` without permissions), so it can't change anything else. (Codex's `exec` cancels MCP tool
calls unless its sandbox is switched off, which is why AniCraft runs the steps itself.) Code:
`src/assistant_cli.rs`.

### Nothing to install by hand

* `scripts/fetch-ai-runtime.ps1` makes `ai-runtime\`: Node.js and npm (official zip, checked
  against Node's SHA256SUMS) and Codex and Gemini CLI (Apache-2.0) installed beside them.
  `packaging\windows\package.ps1 -AiRuntime <folder>` puts it in the MSI and the portable zip,
  beside `anicraft.exe`. The installer then needs no internet, and the computer no Node.js.
* Claude Code may not be passed on in another installer (Anthropic's licence), so Install Claude
  Code installs it on first use with that npm, into the settings folder's `AI apps`. It needs the
  internet once.
* AniCraft looks for an app in `AI apps` first, then `ai-runtime\apps`, then the PATH, and runs it
  with the bundled Node.js first on its PATH.
* It compares the installed version (`--version`) with the newest on npm and offers Update at the
  top of the chat; the update goes to `AI apps` and is used from the next message (no restart).

## Several chats

The tabs above the chat ("1 · Codex", "2 · Claude Code", …) are separate chats, each with its own
service and model; "+ Chat" opens another (six at most), × closes one (it stays in the history).
They all keep working whichever is shown; their edits to the document run one after another,
each its own undo step.

### Gemini on your Google account: Antigravity

Google ended personal Google-account sign-in for Gemini CLI ("Gemini Code Assist for
individuals"; the service answers that the client "is no longer supported" and points to
Antigravity), so the Gemini button uses Antigravity's command line (`agy`, in `~/.gemini/bin`),
signed in with the person's Google account (`~/.gemini/oauth_creds.json`). Its `-p` takes the
message only on the command line, too short for AniCraft's, so the request goes to
`anicraft-request.md` in the app's empty folder and the line asks it to read and answer that;
`--sandbox` keeps it from running anything. `agy models` lists its models (Gemini 4, Gemini 3.8
Flash and others). Antigravity installs from Google's own installer (antigravity.google); AniCraft
only runs `agy update`. The More button lists the services that take an API key, and nothing else.
