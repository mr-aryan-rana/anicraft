"""AI drawing bench for the AniCraft assistant.

Runs the assistant's app loop (the same prompt, steps, check rounds and tools as
src/assistant.rs and src/assistant_cli.rs) against one AI app, on a fresh document, with a
reference picture, and records every round: what the app said, the steps it sent, what failed,
a picture of the frame after each round, and the saved result.

    python -I scripts/assistant_bench.py <codex|claude-code|antigravity> <out-dir> <picture>

The guidance is read from src/assistant_cli.rs each run, so edit it there and rerun. Programs
are found where AniCraft puts them; set ANICRAFT_CLI, ANICRAFT_CODEX, ANICRAFT_CLAUDE,
ANICRAFT_AGY or ANICRAFT_AGY_MODEL to point elsewhere. Needs Pillow. See
docs/assistant-drawing-guide.md.
"""
import base64, json, os, re, subprocess, sys, time
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
SRC = ROOT / "src" / "assistant_cli.rs"
LOCAL = Path(os.environ.get("LOCALAPPDATA", Path.home()))
ROAMING = Path(os.environ.get("APPDATA", Path.home()))
INSTALL = LOCAL / "Programs" / "AniCraft"
CLI = os.environ.get("ANICRAFT_CLI", str(INSTALL / "anicraft-cli.exe"))
PROGRAMS = {
    "codex": os.environ.get("ANICRAFT_CODEX", str(INSTALL / "ai-runtime" / "apps" / "codex.cmd")),
    "claude-code": os.environ.get("ANICRAFT_CLAUDE", str(ROAMING / "AniCraft" / "AI apps" / "claude.cmd")),
    "antigravity": os.environ.get("ANICRAFT_AGY", str(Path.home() / ".gemini" / "bin" / "agy.exe")),
}
MODELS = {"antigravity": os.environ.get("ANICRAFT_AGY_MODEL", "")}
NODE_DIR = str(INSTALL / "ai-runtime" / "node")
MESSAGE = "Create this character from the picture and animate it walking."
TIMEOUT = 1500


def rust_const(src, name):
    m = re.search(r'const %s: &str = "(.*?)";\n' % name, src, re.S)
    body = m.group(1)
    body = re.sub(r"\\\n\s*", "", body)  # line continuation
    return body.replace('\\"', '"').replace("\\n", "\n").replace("\\\\", "\\")


def rust_usize(src, name):
    return int(re.search(r"const %s: usize = (\d+);" % name, src).group(1))


SOURCE = SRC.read_text(encoding="utf-8")
INSTRUCTIONS = rust_const(SOURCE, "INSTRUCTIONS")
DRAWING = rust_const(SOURCE, "DRAWING")
MAX_ROUNDS = rust_usize(SOURCE, "MAX_ROUNDS")
LOOKS = rust_usize(SOURCE, "LOOKS")
LEFT_OUT = re.search(r'const LEFT_OUT: \[&str; \d+\] = \[(.*?)\];', SOURCE).group(1).replace('"', "").replace(" ", "").split(",")


def catalog():
    cmds = json.loads(subprocess.run([CLI, "commands"], capture_output=True, text=True, encoding="utf-8").stdout)
    cmds = cmds if isinstance(cmds, list) else cmds["commands"]
    out = []
    for c in cmds:
        i = c["id"]
        if i == "view.assistant" or (i != "file.import" and i.split(".")[0] in LEFT_OUT):
            continue
        if i.startswith("view.") and not c.get("mutates"):
            continue
        p = c["params"]
        out.append(f"{i}: {p[:220]}{'…' if len(p) > 220 else ''}")
    return "\n".join(out)


class Doc:
    """The document, live in `anicraft-cli mcp`, as the window is for the app."""

    def __init__(self, path, root):
        self.p = subprocess.Popen([CLI, "mcp", "--automation-read-root", str(root), "--automation-write-root", str(root), str(path)],
                                  stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True, encoding="utf-8", bufsize=1)
        self.n = 0
        self.rpc("initialize", {"protocolVersion": "2024-11-05", "capabilities": {}, "clientInfo": {"name": "bench", "version": "1"}})

    def rpc(self, method, params):
        self.n += 1
        self.p.stdin.write(json.dumps({"jsonrpc": "2.0", "id": self.n, "method": method, "params": params}) + "\n")
        self.p.stdin.flush()
        while True:
            line = self.p.stdout.readline()
            if not line:
                raise RuntimeError("mcp closed")
            msg = json.loads(line)
            if msg.get("id") == self.n:
                return msg

    def tool(self, name, args):
        r = self.rpc("tools/call", {"name": name, "arguments": args})
        if "error" in r:
            return {"isError": True, "text": json.dumps(r["error"]), "png": None}
        res = r["result"]
        text = "\n".join(c.get("text", "") for c in res.get("content", []) if c.get("type") == "text")
        png = next((c["data"] for c in res.get("content", []) if c.get("type") == "image"), None)
        return {"isError": res.get("isError", False), "text": text, "png": png}

    def info(self):
        return json.loads(self.tool("anicraft_document", {})["text"])


def state(doc):
    info = doc.info()
    full = json.dumps(info, separators=(",", ":"))
    if len(full) > 6000:
        full = full[:6000] + "…"
    st = info["stage"]
    layers = ", ".join(f"'{l['name']}'" for l in info["layers"])
    head = (f"[AniCraft, as this was sent: stage {st['width']}x{st['height']} at {st['fps']} fps; current frame {info['frame']} (0-based); "
            f"layers, top first: {layers}; {len(info.get('selection', []))} element(s) selected.]")
    return f"{head}\n{full}"


def transcript(turns):
    out = []
    for t in turns[-40:]:
        if t[0] == "user":
            out.append(f"Person: {t[1]}")
        elif t[0] == "you":
            ran = f" [steps sent: {', '.join(s.get('command', '?') for s in t[2])}]" if t[2] else ""
            out.append(f"You: {t[1].strip()}{ran}")
        elif t[0] == "result":
            flat = " ".join(t[1].split())
            flat = flat[:4000] + ("…" if len(flat) > 4000 else "")
            out.append(f"AniCraft: the steps failed: {t[1][:400]}" if t[2] else f"AniCraft: the steps ran and answered: {flat}")
    return "\n".join(out)


def prompt(st, turns, images, imports, look):
    pics = ""
    if images:
        pics += "\n\n## Pictures the person attached (look at them)\n" + "\n".join(f"- {p}" for p in images)
    if imports:
        from PIL import Image
        def import_line(path):
            with Image.open(path) as image:
                width, height = image.size
            return f"- path: {json.dumps(str(path))}; pixels: {width}x{height}"
        files = "\n".join(import_line(path) for path in imports)
        pics += ("\n\n## Pictures prepared for file.import\nThese copies have a plain background made clear so only the drawing is traced. "
                 "Use exactly the quoted path value as file.import.path; text outside the quotes is not part of the filename.\n" + files)
    if look:
        pics += (f"\n\n## Check your work\nYour steps ran. This picture is the current frame as it looks now: {look}\nLook at it and compare it with what the person asked "
                 "(and their reference picture). If something is missing, misplaced, the wrong size or colour, or doesn't look like what was asked, send steps that fix it "
                 "(edit.undo takes back a step). If there is more to do, such as posing the parts you built, send those steps. If it is right and finished, answer in one sentence with no block.")
    return f"{INSTRUCTIONS}\n\n{DRAWING}\n\n## AniCraft commands (id: params)\n{CATALOG}\n\n## The document now\n{st}{pics}\n\n## The conversation so far (answer the last message)\n{transcript(turns)}\n"


FENCE = "```anicraft-steps"


def parse(answer):
    at = answer.find(FENCE)
    if at < 0:
        return answer.strip(), None
    after = answer[at + len(FENCE):]
    end = after.find("```")
    if end < 0:
        return answer[:at].strip(), "the block of steps wasn't closed"
    try:
        v = json.loads(after[:end].strip())
    except Exception as e:  # noqa: BLE001
        return answer[:at].strip(), str(e)
    if isinstance(v, dict):
        v = v.get("steps")
    if not isinstance(v, list) or not all(isinstance(s, dict) and "command" in s for s in v):
        return answer[:at].strip(), "the steps weren't a list of commands"
    return (answer[:at] + after[end + 3:]).strip(), v


def clear_background(src, dst):
    from PIL import Image
    im = Image.open(src).convert("RGBA")
    w, h = im.size
    px = im.load()
    bg = px[0, 0][:3]
    like = lambda c: sum(abs(c[k] - bg[k]) for k in range(3)) < 60  # noqa: E731
    edge = [(x, 0) for x in range(w)] + [(x, h - 1) for x in range(w)] + [(0, y) for y in range(h)] + [(w - 1, y) for y in range(h)]
    if sum(like(px[p]) for p in edge) * 10 >= len(edge) * 9:
        seen = set()
        todo = [p for p in edge if like(px[p])]
        while todo:
            p = todo.pop()
            if p in seen:
                continue
            seen.add(p)
            c = px[p]
            px[p] = (c[0], c[1], c[2], 0)
            x, y = p
            for q in ((x - 1, y), (x + 1, y), (x, y - 1), (x, y + 1)):
                if 0 <= q[0] < w and 0 <= q[1] < h and q not in seen and like(px[q]):
                    todo.append(q)
    im.save(dst)
    return w, h


def run_app(provider, work, text, images, deep):
    prog = PROGRAMS[provider]
    env = dict(os.environ)
    env["PATH"] = NODE_DIR + os.pathsep + env["PATH"]
    model = MODELS.get(provider)
    stdin = text
    if provider == "claude-code":
        cmd = [prog, "-p", "--output-format", "json", "--tools", "Read", "--strict-mcp-config"]
    elif provider == "codex":
        cmd = [prog, "exec", "--skip-git-repo-check", "--sandbox", "read-only", "--color", "never", "-c",
               "model_reasoning_effort=medium" if deep else "model_reasoning_effort=low"]
        for i in images:
            cmd += ["-i", str(i)]
        cmd.append("-")
    else:
        has_effort = bool(model) and model.rsplit("-", 1)[-1] in ("low", "medium", "high", "xhigh", "max")
        cmd = [prog, "--sandbox"] + ([] if has_effort else ["--effort", "medium" if deep else "low"]) + ["--print-timeout", "1200s",
               "-p=Read the file anicraft-request.md in this folder and answer it exactly as it asks. Do not create, change or delete any file."]
        if model:
            cmd += ["--model", model]
        (work / "anicraft-request.md").write_text(text, encoding="utf-8")
        stdin = ""
    t0 = time.time()
    r = subprocess.run(cmd, input=stdin, capture_output=True, text=True, encoding="utf-8", errors="replace", cwd=work, env=env, timeout=TIMEOUT)
    secs = time.time() - t0
    if r.returncode != 0:
        return None, f"exit {r.returncode}: {(r.stderr or r.stdout)[-800:]}", secs, None
    out = r.stdout
    tokens = None
    if provider == "claude-code":
        try:
            v = json.loads(out.strip())
            out = v.get("result", out)
            u = v.get("usage", {})
            tokens = (u.get("input_tokens", 0) + u.get("cache_read_input_tokens", 0) + u.get("cache_creation_input_tokens", 0), u.get("output_tokens", 0))
        except Exception:  # noqa: BLE001
            pass
    elif provider == "codex":
        m = re.findall(r"tokens used\s*([\d,]+)", r.stderr)
        tokens = m[-1] if m else None
    return out, None, secs, tokens


def main():
    provider, out = sys.argv[1], Path(sys.argv[2])
    picture = Path(sys.argv[3]) if len(sys.argv) > 3 else None
    out.mkdir(parents=True, exist_ok=True)
    work = out / "app"  # the app's own empty folder
    (work / "attachments").mkdir(parents=True, exist_ok=True)
    docdir = out / "doc"
    docdir.mkdir(exist_ok=True)
    doc_path = docdir / "bench.anicraft"
    if doc_path.exists():
        doc_path.unlink()
    subprocess.run([CLI, "new", "--out", str(doc_path), "--width", "1280", "--height", "720"], capture_output=True)
    images, imports = [], []
    if picture:
        att = work / "attachments" / ("picture-1" + picture.suffix.lower().replace("jpeg", "jpg"))
        att.write_bytes(picture.read_bytes())
        images.append(att)
        clear_background(picture, docdir / "reference-1.png")
        imports.append(docdir / "reference-1.png")
    doc = Doc(doc_path, docdir)
    turns = [("user", MESSAGE)]
    log = {"provider": provider, "message": MESSAGE, "rounds": []}
    rounds, looks, look = 0, 0, None
    while True:
        st = state(doc)
        imgs = list(images) + ([look] if look else [])
        text = prompt(st, turns, [str(i) for i in images], imports, str(look) if look else None)
        answer, err, secs, tokens = run_app(provider, work, text, imgs, True)
        rnd = {"round": rounds + 1, "look": look is not None, "secs": round(secs), "tokens": tokens}
        look = None
        if err:
            rnd["error"] = err
            log["rounds"].append(rnd)
            break
        words, steps = parse(answer)
        rnd["words"] = words[:1500]
        rounds += 1
        if isinstance(steps, str) or not steps:
            rnd["steps"] = 0
            rnd["note"] = steps if isinstance(steps, str) else "no steps: finished"
            turns.append(("you", words, []))
            log["rounds"].append(rnd)
            break
        rnd["steps"] = len(steps)
        rnd["commands"] = [s["command"] for s in steps]
        rnd["steps_full"] = steps
        turns.append(("you", words, steps))
        res = doc.tool("anicraft_run_script", {"steps": steps})
        failed = res["isError"]
        rnd["failed"] = res["text"][:600] if failed else None
        turns.append(("result", res["text"], failed))
        shot = doc.tool("anicraft_render", {})
        if shot["png"]:
            (out / f"round-{rounds}.png").write_bytes(base64.b64decode(shot["png"]))
        log["rounds"].append(rnd)
        (out / "log.json").write_text(json.dumps(log, indent=1, ensure_ascii=False), encoding="utf-8")
        if rounds >= MAX_ROUNDS:
            break
        if not failed and looks < LOOKS and shot["png"]:
            looks += 1
            look = work / "attachments" / "frame-now.png"
            look.write_bytes(base64.b64decode(shot["png"]))
            continue
        if failed:
            continue
        break
    saved = doc.tool("anicraft_run", {"command": "file.save_as", "params": {"path": str(docdir / "result.anicraft"), "confirm": True}})
    log["saved"] = saved["text"][:300]
    log["total_secs"] = sum(r["secs"] for r in log["rounds"])
    (out / "log.json").write_text(json.dumps(log, indent=1, ensure_ascii=False), encoding="utf-8")
    print(json.dumps({k: v for k, v in log.items() if k != "rounds"}), [(r["round"], r.get("steps"), bool(r.get("failed")), r.get("error", "")[:200]) for r in log["rounds"]])


CATALOG = catalog()
if __name__ == "__main__":
    main()
