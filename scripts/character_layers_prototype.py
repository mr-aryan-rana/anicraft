"""Prototype: picture -> traced character on named part layers, with one AI call that only labels.

python -I layers.py <claude-code|codex> <out-dir> <picture>
"""
import json, re, subprocess, sys, time, base64, os
from pathlib import Path
sys.path.insert(0, str(Path(__file__).parent))
import assistant_bench as bench  # Doc, clear_background, run_app, CLI, PROGRAMS

PARTS = ["hair", "face", "ear_l", "ear_r", "eyebrow_l", "eyebrow_r", "eye_l", "eye_r", "nose", "mouth",
         "neck", "torso", "arm_l", "arm_r", "leg_l", "leg_r", "tail", "wing_l", "wing_r", "other"]
LIMBS = {"arm": ["upper", "lower", "hand"], "leg": ["upper", "lower", "foot"]}


def shapes_of(doc_json, frame_items):
    """id -> (colour, bounds) for the traced shapes on the source layer."""
    bounds = {it["id"]: it["bounds"] for it in frame_items}
    colours = {}

    def walk(v):
        if isinstance(v, dict):
            if "id" in v and isinstance(v.get("kind"), dict):
                k = v["kind"]
                sh = k.get("Shape") or k.get("shape")
                if isinstance(sh, dict):
                    f = sh.get("fill")
                    c = None
                    if isinstance(f, dict):
                        s = f.get("Solid") or f.get("solid")
                        if isinstance(s, str):
                            c = s
                        elif isinstance(s, dict) and "r" in s:
                            c = "#%02x%02x%02x" % tuple(round(max(0, min(1, s[k])) * 255) for k in "rgb")
                        elif isinstance(s, list):
                            c = "#" + "".join(f"{int(x * 255 if x <= 1 else x):02x}" for x in s[:3])
                    elif isinstance(f, str):
                        c = f
                    colours[v["id"]] = c
            for x in v.values():
                walk(x)
        elif isinstance(v, list):
            for x in v:
                walk(x)
    walk(doc_json)
    out = []
    for i, b in bounds.items():
        out.append({"id": i, "colour": colours.get(i), "box": [round(x) for x in b]})
    return out


def label_prompt(pic, shapes, size):
    lines = "\n".join(f"{s['id']} {s['colour']} {s['box'][0]},{s['box'][1]},{s['box'][2]},{s['box'][3]}" for s in shapes)
    return f"""Look at the picture file {pic} ({size[0]}x{size[1]} px). It was traced into the coloured shapes listed below
(one per line: id, fill colour, box x0,y0,x1,y1 in the picture's pixels).

1. Give every shape id one part name from: {", ".join(PARTS)}.
   _l and _r mean the character's left and right as they appear on the picture's left and right side.
   A sleeve belongs to its arm; a shoe or sock to its leg; shirt and shorts/skirt to torso, except the half of
   the shorts around each leg, which belongs to that leg; outlines and shading go with the part they outline.
2. Give the joints in the picture's pixels: for each arm shoulder, elbow, wrist; for each leg hip, knee, ankle;
   and the neck point (where the head turns).

Answer with only this JSON, no other text:
{{"parts": {{"<id>": "<part>", ...}}, "joints": {{"arm_l": [[sx,sy],[ex,ey],[wx,wy]], "arm_r": [...], "leg_l": [[hx,hy],[kx,ky],[ax,ay]], "leg_r": [...], "neck": [x,y]}}}}

Shapes:
{lines}
"""


def main():
    provider, out, picture = sys.argv[1], Path(sys.argv[2]), Path(sys.argv[3])
    out.mkdir(parents=True, exist_ok=True)
    work = out / "app"
    (work / "attachments").mkdir(parents=True, exist_ok=True)
    docdir = (out / "doc").resolve()
    docdir.mkdir(exist_ok=True)
    pic = work / "attachments" / ("picture-1" + picture.suffix.lower())
    pic.write_bytes(picture.read_bytes())
    w, h = bench.clear_background(picture, docdir / "reference-1.png")
    path = docdir / "c.anicraft"
    if path.exists():
        path.unlink()
    subprocess.run([bench.CLI, "new", "--out", str(path), "--width", "1280", "--height", "720"], capture_output=True)
    doc = bench.Doc(path, docdir)
    t0 = time.time()
    run = lambda steps: doc.tool("anicraft_run_script", {"steps": [{"command": c, "params": p} for c, p in steps]})
    r = run([("layer.rename", {"name": "Source"}), ("file.import", {"path": str(docdir / "reference-1.png"), "x": 0, "y": 0, "layer": "active"}),
             ("edit.select_all", {}), ("modify.trace_bitmap", {"color_threshold": 60, "min_area": 20}), ("edit.deselect", {})])
    assert not r["isError"], r["text"][:500]
    src_layer = doc.info()["layer"]
    items = json.loads(doc.tool("anicraft_run", {"command": "frames.artwork", "params": {"first": 0, "last": 0}})["text"])["result"]["items"]
    doc.tool("anicraft_run", {"command": "file.save_as", "params": {"path": str(docdir / "traced.anicraft"), "confirm": True}})
    shapes = shapes_of(json.loads((docdir / "traced.anicraft").read_text(encoding="utf-8")), items)
    prompt = label_prompt(pic, shapes, (w, h))
    (out / "label-prompt.txt").write_text(prompt, encoding="utf-8")
    t1 = time.time()
    answer, err, secs, tokens = bench.run_app(provider, work, prompt, [pic], True)
    if err:
        print("AI error", err); return
    m = re.search(r"\{.*\}", answer, re.S)
    plan = json.loads(m.group(0))
    (out / "labels.json").write_text(json.dumps(plan, indent=1), encoding="utf-8")
    t2 = time.time()
    # Group by part and move each group to its own layer, by id.
    groups = {}
    for i, part in plan["parts"].items():
        groups.setdefault(part, []).append(int(i))
    order = ["leg_r", "arm_r", "ear_r", "leg_l", "torso", "neck", "arm_l", "ear_l", "face", "eye_l", "eye_r", "eyebrow_l", "eyebrow_r", "nose", "mouth", "hair", "tail", "wing_l", "wing_r"]
    layer_of = {}
    for part in order:
        ids = groups.get(part)
        if not ids:
            continue
        r = run([("layer.select", {"layer": src_layer}), ("element.select", {"ids": ids, "layer": src_layer}), ("edit.cut", {}),
                 ("layer.new", {"name": part}), ("edit.paste_in_place", {})])
        if r["isError"]:
            print("move", part, r["text"][:300]); continue
        layer_of[part] = doc.info()["layer"]
    # Limbs in three: cut on the limb's own layer at the joints, every other layer locked.
    all_layers = [l["id"] for l in doc.info()["layers"]]
    for limb, kind in (("arm_l", "arm"), ("arm_r", "arm"), ("leg_l", "leg"), ("leg_r", "leg")):
        lid = layer_of.get(limb)
        j = plan.get("joints", {}).get(limb)
        if not lid or not j:
            continue
        lock = [("layer.set_properties", {"layer": x, "locked": x != lid}) for x in all_layers]
        run(lock)
        (sx, sy), (ex, ey), (wx, wy) = j
        names = LIMBS[kind]
        # Lower piece first (below the wrist/ankle), then the middle (elbow..wrist).
        for name, y0, y1, pivot in ((names[2], wy, 99999, (wx, wy)), (names[1], ey, wy, (ex, ey))):
            r = run([("layer.select", {"layer": lid}), ("edit.deselect", {}), ("raw.select_rect", {"x0": -99999, "y0": y0, "x1": 99999, "y1": y1}),
                     ("edit.cut", {}), ("layer.new", {"name": f"{limb}_{name}"}), ("edit.paste_in_place", {}),
                     ("modify.convert_to_symbol", {"name": f"{limb}_{name}"}), ("modify.transformation_point", {"x": pivot[0], "y": pivot[1]}),
                     ("layer.set_properties", {"locked": True})])
            if r["isError"]:
                print("cut", limb, name, r["text"][:300])
        run([("layer.set_properties", {"layer": lid, "locked": False}), ("layer.rename", {"layer": lid, "name": f"{limb}_{names[0]}"}),
             ("layer.select", {"layer": lid, "select": True}), ("modify.convert_to_symbol", {"name": f"{limb}_{names[0]}"}),
             ("modify.transformation_point", {"x": sx, "y": sy})])
        all_layers = [l["id"] for l in doc.info()["layers"]]
    info = doc.info()
    run([("layer.set_properties", {"layer": l["id"], "locked": False}) for l in info["layers"]])
    names = [l["name"] for l in info["layers"]]
    left = [l["name"] for l in info["layers"] if l["name"] == "Source" and any(k["elements"] for k in l["keyframes"])]
    doc.tool("anicraft_run", {"command": "file.save_as", "params": {"path": str(docdir / "result.anicraft"), "confirm": True}})
    t3 = time.time()
    rep = {"provider": provider, "shapes": len(shapes), "prompt_chars": len(prompt), "ai_secs": round(secs), "tokens": tokens,
           "trace_secs": round(t1 - t0, 1), "layer_secs": round(t3 - t2, 1), "layers": names, "unlabelled_left_on_source": bool(left),
           "parts": {k: len(v) for k, v in groups.items()}}
    (out / "report.json").write_text(json.dumps(rep, indent=1), encoding="utf-8")
    print(json.dumps(rep))


if __name__ == "__main__":
    main()
