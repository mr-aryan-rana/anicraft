import json

with open("exact_boy_character_steps.json", "r", encoding="utf-8") as f:
    steps = json.load(f)

svg_parts = ['<svg xmlns="http://www.w3.org/2000/svg" viewBox="260 50 500 930" width="100%" height="100%">']

for step in steps:
    cmd = step["command"]
    p = step["params"]
    
    if cmd == "draw.rect":
        if p.get("fill") == "#ffffff":
            continue # skip full white bg in snippet if desired, or keep it
        fill = p.get("fill") or "none"
        stroke = p.get("stroke") or "none"
        sw = p.get("stroke_width", 1)
        svg_parts.append(f'<rect x="{p["x"]}" y="{p["y"]}" width="{p["w"]}" height="{p["h"]}" fill="{fill}" stroke="{stroke}" stroke-width="{sw}" />')
    elif cmd == "draw.ellipse":
        fill = p.get("fill") or "none"
        stroke = p.get("stroke") or "none"
        sw = p.get("stroke_width", 1)
        cx = p["x"] + p["w"] / 2
        cy = p["y"] + p["h"] / 2
        rx = p["w"] / 2
        ry = p["h"] / 2
        svg_parts.append(f'<ellipse cx="{cx}" cy="{cy}" rx="{rx}" ry="{ry}" fill="{fill}" stroke="{stroke}" stroke-width="{sw}" />')
    elif cmd == "draw.line":
        stroke = p.get("stroke") or "#000000"
        sw = p.get("stroke_width", 1)
        svg_parts.append(f'<line x1="{p["x0"]}" y1="{p["y0"]}" x2="{p["x1"]}" y2="{p["y1"]}" stroke="{stroke}" stroke-width="{sw}" stroke-linecap="round" />')
    elif cmd == "draw.path":
        fill = p.get("fill") or "none"
        stroke = p.get("stroke") or "none"
        sw = p.get("stroke_width", 1)
        svg_parts.append(f'<path d="{p["d"]}" fill="{fill}" stroke="{stroke}" stroke-width="{sw}" stroke-linejoin="round" stroke-linecap="round" />')

svg_parts.append('</svg>')
svg_text = "\n".join(svg_parts)

with open("exact_boy_character.svg", "w", encoding="utf-8") as f:
    f.write(svg_text)

print("Exact SVG generated successfully.")
