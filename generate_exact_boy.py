import json

# Exact 1024x1024 coordinates matching media_1795938905120_82d93807.jpg
# Center X = 512

steps = []

def add(cmd, params):
    steps.append({"command": cmd, "params": params})

# Background
add("layer.new", {"name": "Background"})
add("draw.rect", {"x": 0, "y": 0, "w": 1024, "h": 1024, "fill": "#ffffff", "stroke": None})

# Layer: Legs & Shoes
add("layer.new", {"name": "Legs & Shoes"})

# Left Leg
add("draw.path", {
    "d": "M 423 760 L 423 850 C 423 858 470 858 470 850 L 470 760 Z",
    "fill": "#FEBD95",
    "stroke": "#E58E62",
    "stroke_width": 2
})

# Right Leg
add("draw.path", {
    "d": "M 554 760 L 554 850 C 554 858 601 858 601 850 L 601 760 Z",
    "fill": "#FEBD95",
    "stroke": "#E58E62",
    "stroke_width": 2
})

# Left Shoe (Angled slightly to the left)
# Ankle cuff (White)
add("draw.path", {
    "d": "M 408 840 C 408 830 458 830 458 840 L 454 865 C 454 870 412 870 412 865 Z",
    "fill": "#FFFFFF",
    "stroke": "#D5D5D5",
    "stroke_width": 2
})
# Left shoe main body (Red)
add("draw.path", {
    "d": "M 403 865 C 395 865 370 890 368 915 C 366 935 390 945 425 940 C 460 935 482 915 480 890 C 478 865 440 865 403 865 Z",
    "fill": "#E5362B",
    "stroke": "#B82219",
    "stroke_width": 2
})
# Left shoe white tongue/strap
add("draw.path", {
    "d": "M 395 878 C 405 870 435 870 445 878 L 442 888 C 432 880 402 880 392 888 Z",
    "fill": "#FFFFFF",
    "stroke": None
})
# Left shoe white sole
add("draw.path", {
    "d": "M 366 920 C 362 935 385 956 425 950 C 465 944 485 925 481 915 C 481 925 460 955 420 958 C 380 960 366 935 366 920 Z",
    "fill": "#FFFFFF",
    "stroke": "#D5D5D5",
    "stroke_width": 2
})

# Right Shoe (Angled slightly to the right)
# Ankle cuff (White)
add("draw.path", {
    "d": "M 566 840 C 566 830 616 830 616 840 L 612 865 C 612 870 570 870 570 865 Z",
    "fill": "#FFFFFF",
    "stroke": "#D5D5D5",
    "stroke_width": 2
})
# Right shoe main body (Red)
add("draw.path", {
    "d": "M 621 865 C 629 865 654 890 656 915 C 658 935 634 945 599 940 C 564 935 542 915 544 890 C 546 865 584 865 621 865 Z",
    "fill": "#E5362B",
    "stroke": "#B82219",
    "stroke_width": 2
})
# Right shoe white tongue/strap
add("draw.path", {
    "d": "M 629 878 C 619 870 589 870 579 878 L 582 888 C 592 880 622 880 632 888 Z",
    "fill": "#FFFFFF",
    "stroke": None
})
# Right shoe white sole
add("draw.path", {
    "d": "M 658 920 C 662 935 639 956 599 950 C 559 944 539 925 543 915 C 543 925 564 955 604 958 C 644 960 658 935 658 920 Z",
    "fill": "#FFFFFF",
    "stroke": "#D5D5D5",
    "stroke_width": 2
})

# Layer: Shorts
add("layer.new", {"name": "Shorts"})
add("draw.path", {
    "d": "M 421 678 L 603 678 L 612 775 L 532 775 L 512 725 L 492 775 L 412 775 Z",
    "fill": "#387377",
    "stroke": "#244E51",
    "stroke_width": 2.5
})
# Center crotch seam
add("draw.line", {
    "x0": 512, "y0": 678,
    "x1": 512, "y1": 725,
    "stroke": "#244E51",
    "stroke_width": 2.5
})

# Layer: Arms & Hands
add("layer.new", {"name": "Arms & Hands"})
# Left Arm & Hand
add("draw.path", {
    "d": "M 390 585 C 380 625 365 680 366 705 C 367 715 355 722 355 730 C 356 738 368 740 372 730 C 375 738 385 736 388 726 C 392 734 402 730 402 720 C 402 708 408 670 414 620 L 414 585 Z",
    "fill": "#FEBD95",
    "stroke": "#E58E62",
    "stroke_width": 2
})
# Right Arm & Hand
add("draw.path", {
    "d": "M 634 585 C 644 625 659 680 658 705 C 657 715 669 722 669 730 C 668 738 656 740 652 730 C 649 738 639 736 636 726 C 632 734 622 730 622 720 C 622 708 616 670 610 620 L 610 585 Z",
    "fill": "#FEBD95",
    "stroke": "#E58E62",
    "stroke_width": 2
})

# Layer: Shirt & Torso
add("layer.new", {"name": "Torso"})
# Main Shirt Body (Orange)
add("draw.path", {
    "d": "M 425 500 Q 380 545 372 585 L 420 598 L 419 686 L 605 686 L 604 598 L 652 585 Q 644 545 599 500 Q 556 525 512 525 Q 468 525 425 500 Z",
    "fill": "#FB641F",
    "stroke": "#D94A08",
    "stroke_width": 2.5
})
# Yellow horizontal stripe across chest
add("draw.path", {
    "d": "M 423 575 L 601 575 L 603 624 L 421 624 Z",
    "fill": "#FEBA31",
    "stroke": None
})
# Collar ring (Dark orange rim)
add("draw.path", {
    "d": "M 466 480 Q 512 516 558 480 C 550 514 474 514 466 480 Z",
    "fill": "#F0530C",
    "stroke": "#D94A08",
    "stroke_width": 2
})

# Layer: Neck
add("layer.new", {"name": "Neck"})
add("draw.path", {
    "d": "M 478 450 L 478 495 Q 512 505 546 495 L 546 450 Z",
    "fill": "#FEBD95",
    "stroke": "#E58E62",
    "stroke_width": 2
})
# Shadow under chin
add("draw.path", {
    "d": "M 478 450 Q 512 480 546 450 Q 512 468 478 450 Z",
    "fill": "#EFA07A",
    "stroke": None
})

# Layer: Head & Hair
add("layer.new", {"name": "Head & Face"})

# Hair Back Volume (Behind ears and head)
add("draw.path", {
    "d": "M 315 280 C 285 180 360 65 512 65 C 664 65 739 180 709 280 C 730 310 740 370 710 390 C 690 405 660 360 655 350 C 600 420 424 420 369 350 C 364 360 334 405 314 390 C 284 370 294 310 315 280 Z",
    "fill": "#8F4021",
    "stroke": "#6D2C12",
    "stroke_width": 2.5
})

# Left Ear
add("draw.ellipse", {"x": 288, "y": 305, "w": 67, "h": 100, "fill": "#FEBD95", "stroke": "#E58E62", "stroke_width": 2.5})
# Left inner ear fold (cartilage)
add("draw.path", {"d": "M 325 330 C 305 345 305 375 325 385 C 335 390 340 375 335 365 C 325 360 325 350 335 345", "stroke": "#D77C50", "stroke_width": 3, "fill": None})

# Right Ear
add("draw.ellipse", {"x": 669, "y": 305, "w": 67, "h": 100, "fill": "#FEBD95", "stroke": "#E58E62", "stroke_width": 2.5})
# Right inner ear fold (cartilage)
add("draw.path", {"d": "M 699 330 C 719 345 719 375 699 385 C 689 390 684 375 689 365 C 699 360 699 350 689 345", "stroke": "#D77C50", "stroke_width": 3, "fill": None})

# Head Skin Base (Face, chubby cheeks, soft chin)
add("draw.path", {
    "d": "M 355 240 C 345 320 345 385 410 440 C 445 470 480 478 512 478 C 544 478 579 470 614 440 C 679 385 679 320 669 240 C 660 160 590 145 512 145 C 434 145 364 160 355 240 Z",
    "fill": "#FEBD95",
    "stroke": "#E58E62",
    "stroke_width": 2.5
})

# Front Hair Fringe & Bangs (Exact traced artist locks)
add("draw.path", {
    "d": "M 345 250 C 355 170 410 65 512 65 C 614 65 669 170 679 250 C 660 230 635 198 630 205 C 625 210 615 220 575 225 C 540 228 515 228 512 205 C 500 206 440 210 435 178 C 420 180 385 182 380 238 C 365 260 350 255 345 250 Z",
    "fill": "#8F4021",
    "stroke": "#6D2C12",
    "stroke_width": 2.5
})

# Eyebrows (Arched, expressive)
add("draw.path", {"d": "M 395 264 Q 425 235 458 252", "stroke": "#6D2C12", "stroke_width": 7, "fill": None})
add("draw.path", {"d": "M 566 252 Q 599 235 629 264", "stroke": "#6D2C12", "stroke_width": 7, "fill": None})

# Left Eye (White sclera)
add("draw.ellipse", {"x": 384, "y": 275, "w": 85, "h": 85, "fill": "#FFFFFF", "stroke": "#6D2C12", "stroke_width": 3})
# Left Iris (Brown & Dark pupil)
add("draw.ellipse", {"x": 402, "y": 277, "w": 65, "h": 81, "fill": "#784831", "stroke": None})
add("draw.ellipse", {"x": 412, "y": 285, "w": 50, "h": 65, "fill": "#1B0F09", "stroke": None})
# Left Eye Highlights (Big top shine, small bottom shine)
add("draw.ellipse", {"x": 420, "y": 292, "w": 20, "h": 22, "fill": "#FFFFFF", "stroke": None})
add("draw.ellipse", {"x": 444, "y": 326, "w": 10, "h": 12, "fill": "#FFFFFF", "stroke": None})

# Right Eye (White sclera)
add("draw.ellipse", {"x": 554, "y": 275, "w": 85, "h": 85, "fill": "#FFFFFF", "stroke": "#6D2C12", "stroke_width": 3})
# Right Iris (Brown & Dark pupil)
add("draw.ellipse", {"x": 557, "y": 277, "w": 65, "h": 81, "fill": "#784831", "stroke": None})
add("draw.ellipse", {"x": 562, "y": 285, "w": 50, "h": 65, "fill": "#1B0F09", "stroke": None})
# Right Eye Highlights (Big top shine, small bottom shine)
add("draw.ellipse", {"x": 570, "y": 292, "w": 20, "h": 22, "fill": "#FFFFFF", "stroke": None})
add("draw.ellipse", {"x": 594, "y": 326, "w": 10, "h": 12, "fill": "#FFFFFF", "stroke": None})

# Button Nose (Curved gentle arc)
add("draw.path", {"d": "M 498 348 Q 512 358 526 348", "stroke": "#C97850", "stroke_width": 4, "fill": None})

# Sweet Smile
add("draw.path", {"d": "M 464 394 Q 512 422 560 394", "stroke": "#8F4021", "stroke_width": 4.5, "fill": None})
# Subtle chin dimple line
add("draw.path", {"d": "M 504 426 Q 512 430 520 426", "stroke": "#E08E66", "stroke_width": 3, "fill": None})

with open("c:/Users/aryan/anicraft-src/exact_boy_character_steps.json", "w", encoding="utf-8") as f:
    json.dump(steps, f, indent=2)

print(f"Generated {len(steps)} exact steps.")
