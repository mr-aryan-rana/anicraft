import json
import xml.etree.ElementTree as ET

# Define vector components of the cartoon boy matching the user's reference image
# Canvas size: 800 x 800 (centered at x=400)

steps = []

def add_step(cmd, params):
    steps.append({"command": cmd, "params": params})

# Background / Setup layer
add_step("layer.new", {"name": "Background"})
add_step("draw.rect", {"x": 0, "y": 0, "w": 800, "h": 800, "fill": "#ffffff", "stroke": None})

# Layer: Legs & Shoes
add_step("layer.new", {"name": "Legs & Shoes"})

# Left Leg
add_step("draw.path", {
    "d": "M 350 490 L 350 580 Q 365 585 380 580 L 380 490 Z",
    "fill": "#FED4B2",
    "stroke": "#D38C65",
    "stroke_width": 2
})

# Right Leg
add_step("draw.path", {
    "d": "M 420 490 L 420 580 Q 435 585 450 580 L 450 490 Z",
    "fill": "#FED4B2",
    "stroke": "#D38C65",
    "stroke_width": 2
})

# Left Shoe (Red sneaker, white sole, white strap)
add_step("draw.path", {
    "d": "M 320 600 C 315 585 335 570 355 575 L 375 580 C 390 582 395 595 390 610 C 370 618 335 615 320 600 Z",
    "fill": "#E53935",
    "stroke": "#B71C1C",
    "stroke_width": 2
})
# Left shoe white tongue/ankle cuff
add_step("draw.path", {
    "d": "M 345 575 C 345 565 375 565 375 575 C 375 580 345 580 345 575 Z",
    "fill": "#FFFFFF",
    "stroke": "#CCCCCC",
    "stroke_width": 1.5
})
# Left shoe white lace strap
add_step("draw.path", {
    "d": "M 335 590 Q 355 585 375 592 L 373 596 Q 355 590 334 594 Z",
    "fill": "#FFFFFF",
    "stroke": None
})
# Left shoe white sole
add_step("draw.path", {
    "d": "M 315 603 C 330 618 375 620 392 612 C 392 617 380 624 355 624 C 330 624 315 615 315 603 Z",
    "fill": "#FFFFFF",
    "stroke": "#DDDDDD",
    "stroke_width": 1.5
})

# Right Shoe (Red sneaker, white sole, white strap)
add_step("draw.path", {
    "d": "M 480 600 C 485 585 465 570 445 575 L 425 580 C 410 582 405 595 410 610 C 430 618 465 615 480 600 Z",
    "fill": "#E53935",
    "stroke": "#B71C1C",
    "stroke_width": 2
})
# Right shoe white tongue/ankle cuff
add_step("draw.path", {
    "d": "M 425 575 C 425 565 455 565 455 575 C 455 580 425 580 425 575 Z",
    "fill": "#FFFFFF",
    "stroke": "#CCCCCC",
    "stroke_width": 1.5
})
# Right shoe white lace strap
add_step("draw.path", {
    "d": "M 465 590 Q 445 585 425 592 L 427 596 Q 445 590 466 594 Z",
    "fill": "#FFFFFF",
    "stroke": None
})
# Right shoe white sole
add_step("draw.path", {
    "d": "M 485 603 C 470 618 425 620 408 612 C 408 617 420 624 445 624 C 470 624 485 615 485 603 Z",
    "fill": "#FFFFFF",
    "stroke": "#DDDDDD",
    "stroke_width": 1.5
})

# Layer: Shorts
add_step("layer.new", {"name": "Shorts"})
add_step("draw.path", {
    "d": "M 345 440 L 455 440 L 465 500 L 425 505 L 400 470 L 375 505 L 335 500 Z",
    "fill": "#267482",
    "stroke": "#1B4F58",
    "stroke_width": 2
})
# Shorts middle seam line
add_step("draw.line", {
    "x0": 400, "y0": 440,
    "x1": 400, "y1": 470,
    "stroke": "#1B4F58",
    "stroke_width": 2
})

# Layer: Arms & Hands
add_step("layer.new", {"name": "Arms"})
# Left Arm & Hand
add_step("draw.path", {
    "d": "M 325 390 C 315 420 310 460 312 485 C 312 495 305 500 306 508 C 308 518 316 518 318 510 C 322 516 328 514 330 505 C 334 511 340 508 340 500 C 342 490 340 465 342 430 L 338 390 Z",
    "fill": "#FED4B2",
    "stroke": "#D38C65",
    "stroke_width": 2
})
# Right Arm & Hand
add_step("draw.path", {
    "d": "M 475 390 C 485 420 490 460 488 485 C 488 495 495 500 494 508 C 492 518 484 518 482 510 C 478 516 472 514 470 505 C 466 511 460 508 460 500 C 458 490 460 465 458 430 L 462 390 Z",
    "fill": "#FED4B2",
    "stroke": "#D38C65",
    "stroke_width": 2
})

# Layer: Torso & Shirt
add_step("layer.new", {"name": "Torso"})
# Shirt body
add_step("draw.path", {
    "d": "M 330 380 Q 300 405 295 425 L 330 435 L 340 445 L 460 445 L 470 435 L 505 425 Q 500 405 470 380 Q 440 395 400 395 Q 360 395 330 380 Z",
    "fill": "#FF681E",
    "stroke": "#D84B05",
    "stroke_width": 2
})
# Yellow chest band
add_step("draw.path", {
    "d": "M 338 410 L 462 410 L 460 430 L 340 430 Z",
    "fill": "#FFBF26",
    "stroke": None
})
# Collar ring
add_step("draw.path", {
    "d": "M 370 373 Q 400 395 430 373 C 425 385 375 385 370 373 Z",
    "fill": "#E64E07",
    "stroke": "#D84B05",
    "stroke_width": 1.5
})

# Layer: Head & Face
add_step("layer.new", {"name": "Head"})

# Back hair silhouette behind head
add_step("draw.path", {
    "d": "M 285 240 C 265 170 315 90 400 85 C 485 90 535 170 515 240 C 530 260 540 300 520 310 C 500 320 480 290 475 285 C 450 310 350 310 325 285 C 320 290 300 320 280 310 C 260 300 270 260 285 240 Z",
    "fill": "#78371B",
    "stroke": "#5A250E",
    "stroke_width": 2
})

# Ears
add_step("draw.ellipse", {"x": 260, "y": 210, "w": 40, "h": 50, "fill": "#FED4B2", "stroke": "#D38C65", "stroke_width": 2})
add_step("draw.path", {"d": "M 275 225 Q 285 235 275 245", "stroke": "#D38C65", "stroke_width": 2, "fill": None})
add_step("draw.ellipse", {"x": 500, "y": 210, "w": 40, "h": 50, "fill": "#FED4B2", "stroke": "#D38C65", "stroke_width": 2})
add_step("draw.path", {"d": "M 525 225 Q 515 235 525 245", "stroke": "#D38C65", "stroke_width": 2, "fill": None})

# Face skin
add_step("draw.path", {
    "d": "M 290 200 C 285 260 310 315 400 315 C 490 315 515 260 510 200 C 505 145 465 130 400 130 C 335 130 295 145 290 200 Z",
    "fill": "#FED4B2",
    "stroke": "#D38C65",
    "stroke_width": 2
})

# Front hair fringe & tufts
add_step("draw.path", {
    "d": "M 285 185 C 290 140 330 100 400 95 C 470 100 510 140 515 185 C 500 175 480 180 470 195 C 460 170 410 175 390 190 C 380 170 340 165 315 190 C 305 180 295 180 285 185 Z",
    "fill": "#873E1E",
    "stroke": "#5A250E",
    "stroke_width": 2
})

# Eyebrows
add_step("draw.path", {"d": "M 340 180 Q 360 170 380 180", "stroke": "#5A250E", "stroke_width": 4, "fill": None})
add_step("draw.path", {"d": "M 420 180 Q 440 170 460 180", "stroke": "#5A250E", "stroke_width": 4, "fill": None})

# Left Eye
add_step("draw.ellipse", {"x": 345, "y": 195, "w": 40, "h": 46, "fill": "#FFFFFF", "stroke": "#5A250E", "stroke_width": 2})
add_step("draw.ellipse", {"x": 352, "y": 198, "w": 30, "h": 38, "fill": "#261710", "stroke": None})
add_step("draw.ellipse", {"x": 357, "y": 202, "w": 10, "h": 12, "fill": "#FFFFFF", "stroke": None})
add_step("draw.ellipse", {"x": 372, "y": 222, "w": 5, "h": 6, "fill": "#FFFFFF", "stroke": None})

# Right Eye
add_step("draw.ellipse", {"x": 415, "y": 195, "w": 40, "h": 46, "fill": "#FFFFFF", "stroke": "#5A250E", "stroke_width": 2})
add_step("draw.ellipse", {"x": 418, "y": 198, "w": 30, "h": 38, "fill": "#261710", "stroke": None})
add_step("draw.ellipse", {"x": 423, "y": 202, "w": 10, "h": 12, "fill": "#FFFFFF", "stroke": None})
add_step("draw.ellipse", {"x": 438, "y": 222, "w": 5, "h": 6, "fill": "#FFFFFF", "stroke": None})

# Nose
add_step("draw.path", {"d": "M 396 235 Q 400 240 404 235", "stroke": "#C87B50", "stroke_width": 2.5, "fill": None})

# Cheeks
add_step("draw.ellipse", {"x": 325, "y": 230, "w": 20, "h": 12, "fill": "#FFB7A580", "stroke": None})
add_step("draw.ellipse", {"x": 455, "y": 230, "w": 20, "h": 12, "fill": "#FFB7A580", "stroke": None})

# Smile
add_step("draw.path", {"d": "M 380 255 Q 400 272 420 255", "stroke": "#873E1E", "stroke_width": 3, "fill": None})

with open("c:/Users/aryan/anicraft-src/boy_character_steps.json", "w", encoding="utf-8") as f:
    json.dump(steps, f, indent=2)

print(f"Generated {len(steps)} steps.")
