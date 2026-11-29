# Plan: any character from a picture, on proper layers, with any AI service

**Goal.** The person attaches a picture and says "draw this character". AniCraft gives back that
exact character, on named layers: hair, face, ears, eyebrows, eyes, nose, mouth, neck, torso, and
every limb in three parts (upper, lower, hand/foot). The same works for animals (legs, tail, ears),
birds (wings, beak, tail, legs) and objects (wheels, doors, lids). It works the same with Claude
Code, Codex, Antigravity and the API services, in one short AI call, at a low token cost.

## The idea: AniCraft does the work, the AI only labels

Earlier attempts asked the AI to draw, cut with boxes and animate over 4–7 rounds. That costs
60–200k tokens a round, and every service drifts in its own way. The new pipeline:

1. **Trace (AniCraft, no AI).** Clear a plain background, trace the picture. Tracing already splits
   the character by colour: hair, eyebrows, eye whites, irises, mouth, shirt, shorts and shoes are
   each separate shapes. ~0.2 s.
2. **Label (AI, one call).** AniCraft sends the picture and a compact list of the traced shapes
   (id, colour, box: ~4,000 characters). The AI answers with JSON only: a part name for each
   shape id, and the joint points (shoulder, elbow, wrist, hip, knee, ankle, neck).
3. **Build (AniCraft, no AI).** Each part's shapes move to their own layer by id (no cutting
   boxes, so nothing is caught by mistake). Each limb is then split at its joints into three
   symbols, on its own layer with every other layer locked, with pivots at the joints. Layers are
   stacked back to front. ~0.1 s.
4. **Check (AniCraft, no AI).** Each layer is rendered alone; empty or oversized layers are
   reported. One optional AI round fixes labels from that report.

## Test results (the boy picture, prototype script)

| Service | AI time | Tokens | Layers | Result |
|---|---|---|---|---|
| Claude Code | 19 s | ~17,000 in, 1,600 out | 24 | All face parts and limbs right |
| Codex | 54 s | ~9,000 | 24 | Same structure; Codex failed every earlier multi-round attempt |
| Previous method (Claude Code) | ~2 min | ~60–75k **per round**, 4 rounds | 6 | Head, body, 2 arms, 2 legs only |

Found in the test, to fix:
- **Shorts went whole to the torso**: one traced shape covers both legs' shorts. AniCraft should
  split torso shapes below the hips at the centre line and give each half to its leg.
- **Knee/ankle cuts slightly off**: part of the shoe landed in the lower leg. Ask for the ankle
  above the shoe top; check each piece's colours after the cut.
- **Ear outline left in the face**: shapes that span two parts need a cut at the boundary
  (same check-and-fix round).

## Work plan

**Step 1: `character.layers` command (core).** Move the prototype (`scripts/character_layers_prototype.py`)
into AniCraft as one command the assistant calls: trace, list shapes, send the label request
through the chosen service, build the layers, return a report. Includes the three fixes above.
The assistant's guidance shrinks to "for a picture, call character.layers".

**Step 2: subject types.** Part vocabularies per type, chosen by the AI in the same call:
- person: hair, face, ears, eyebrows, eyes, nose, mouth, neck, torso, arm/leg × 3
- four-legged animal: head, ears, eyes, nose/muzzle, mouth, neck, body, leg × 3 ×4, tail × 3
- bird: head, beak, eyes, body, wing × 3 (shoulder, forearm, tip), tail, leg × 2
- object/vehicle: body plus moving parts (wheels, doors, lids)
Test pictures needed: a dog or cat, a bird, a vehicle, a side view, a photo-like person.

**Step 3: motion presets.** `motion.apply {preset}` for the rig the command built: walk, run,
idle, wave, blink, talk (mouth layers), for person, animal and bird; keyframes with easing and
overlapping action. Separate face layers make blink and talk possible.

**Step 4: optional free local helpers (no tokens, offline).** Only where the AI label call is
weak:
- **rembg** (MIT, U²-Net, ~170 MB model): background removal for photos and busy backgrounds
  (today only plain backgrounds are cleared).
- **MediaPipe Pose / Face Mesh** (Apache-2.0, a few MB): exact joint and face points for
  realistic people, zero tokens. Not reliable on cartoons, so the AI's joints stay the default.
- **OpenCV** (already installed): colour clustering to merge tiny traced shapes before labelling,
  which shrinks the list and the tokens.
- **MobileSAM / SAM 2** (Apache-2.0, ~40 MB / larger): pixel-exact part masks for photo-like
  characters, which tracing flattens. Later, with Step 5.
Each is a separate download; none is needed for cartoon characters like the test.

**Step 5: photo-like characters.** Trace flattens photos into colour areas. For those, cut the
bitmap itself into part layers along masks (from SAM or the AI's labels) and animate the pieces.

**Step 6: the bench as a suite.** Ten pictures (person front and side, child, animal, bird,
vehicle, photo-like), each service, scored on: layers present, pixels in the wrong layer, time,
tokens. Run on every change; keep the table in `docs/assistant-drawing-guide.md`.

## Order

1. Step 1, `character.layers` with the three fixes: removes most failures for every service.
2. Step 6, the suite: so every later change is measured.
3. Step 2, animals, birds and objects (needs the test pictures).
4. Step 3, motion presets.
5. Steps 4–5, local helpers and photo-like characters, as the suite shows they are needed.
