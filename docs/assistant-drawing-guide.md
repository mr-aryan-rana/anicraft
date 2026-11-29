# AI Assistant: bringing a picture to life

How the AI Assistant turns a character picture into an animated puppet, what each AI service is
like at it, and how to test changes to its guidance.

## Asking for it

1. Open the AI Assistant (Ctrl+Alt+I) and pick a service.
2. Attach the picture with **+** (a plain white or single-colour background works best).
3. Ask, for example: *"Create this character and animate it walking."*
4. Wait for a few rounds: the AI traces, cuts, fits and poses, and is shown the frame after each
   round to check and correct its work. Every change is one Ctrl+Z.

Follow-up messages ("make the steps bigger", "now wave") keep using the last picture you attached.

## Two methods

| | Trace and cut (default) | Warp mesh |
|---|---|---|
| Looks | Nearly identical vector copy | The picture's exact pixels |
| Moves | Rigid parts turning at joints | Pixels bent around joint pins |
| Editable | Yes: shapes, colours, symbols | No: it stays a picture |
| Ask for it | Default | "keep the exact pixels" or "soft bending" |

Trace and cut, step by step:

1. **Trace**: the picture is imported at its own size (its pixels are stage coordinates) and
   traced into vector shapes. AniCraft clears a plain background first so only the character is
   traced.
2. **Cut**: each moving part (arms, legs, head) is cut out with a box, becomes a symbol on its
   own layer with its pivot at the joint, and is locked so the next box can't cut into it.
   Same-colour joint covers (no outline) hide gaps when parts turn.
3. **Fit and test**: everything is scaled onto the stage; each limb is test-turned about 20°
   and checked before animating.
4. **Pose**: a 24-frame walk loop on keyframes with tweens. A front-facing figure walks on the
   spot with a smaller leg swing so the legs don't cross.

## Services compared (same picture, same request)

| Service | Result | Time | Notes |
|---|---|---|---|
| Claude Code | Clean walking puppet, nearly identical to the picture | ~2 min | Best results; reads about 60,000–75,000 tokens a round |
| Codex | Completes; a box set slightly off can drag part of the shirt | ~3 min | Improved by the box-selection fix |
| Antigravity (Gemini) | Traces well; the cutting round is slow | 10+ min a round | Gets up to 20 minutes a round |

## Why results used to go wrong (fixed)

- **The picture wasn't seen**: the apps were told not to use tools, so some never opened the
  picture. They are now told to open every picture file listed.
- **A reply lost the picture**: only pictures on the latest message were sent. Now the last
  picture in the chat is used.
- **Import refused**: when AniCraft is started from inside another app's package (such as the
  Claude desktop app), Windows redirects new files under AppData, and the folder check refused the
  prepared picture. The real landing folder is now allowed too. Opening AniCraft from its own
  shortcut avoids the redirection entirely.
- **A box took a whole shirt**: shapes too detailed to cut together were taken whole. They are
  now cut one at a time; a shape that can't be cut even alone is taken only when mostly inside
  the box.
- **Too many tokens**: Claude Code loaded every tool, plug-in and MCP server of the person's own
  setup into each round (about 190,000 tokens). It now gets only the Read tool and no MCP servers.

## Testing guidance changes: the bench

`scripts/assistant_bench.py` runs the assistant's exact loop (prompt, steps, check rounds and
tools, read from `src/assistant_cli.rs`) against one AI app on a fresh document:

```
python -I scripts/assistant_bench.py claude-code out/claude path/to/picture.png
python -I scripts/assistant_bench.py codex out/codex path/to/picture.png
python -I scripts/assistant_bench.py antigravity out/agy path/to/picture.png
```

Each run writes `log.json` (what the AI said, its steps, what failed, time and tokens per round),
`round-N.png` (the frame after each round) and `doc/result.anicraft`. Render the walk with
`anicraft-cli gif doc/result.anicraft --out walk.gif`. Edit the guidance (`DRAWING` in
`src/assistant_cli.rs`), rerun, compare. Needs Pillow; the apps must be installed and signed in.
