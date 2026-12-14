# Using Scena as an agent

Scena turns a short script into a filmed scene: objects from a library, placed relative to each
other, and shots in which the camera follows what you name. You never key the camera. You give it a
rule and move the subject.

## The loop

1. `scena spec` once. It is the whole language.
2. `scena objects [words]` to see what you may add. Read the sizes: the layout is in metres.
3. Write the scene alone (a script whose last line is the scene) and `scena check` it. The plan shows
   the layout from above.
4. Add shots and check again. Read the status line first, then each shot's lines.
5. `scena build -o film.glb` when the status is OK.
6. `scena render` for the finished look. It is slow; do it once.

Over MCP the same steps are `scena_spec`, `scena_objects`, `scena_check`, `scena_build`,
`scena_render`. `scena_check` returns the report and two pictures in one call. `scena_frame` gives
one larger picture of one moment.

## Reading the report

The first line is the status: `OK`, `REFUSED` or `ERROR`.

- `ERROR` means the script is wrong: an unknown step, option, object or clip, or a step that runs
  past its shot. The message names the line and the nearest match.
- `REFUSED` means the script is well formed but the shot is wrong: the subject left the picture,
  something hides it, the camera is inside an object or under the floor, or two things overlap. The
  message gives the time and the fix. The pictures still come back, so you can see it.
- `WARN` lines do not stop a build. Read them: `cropped`, `partly_hidden`, `jump_cut`, `whip` and
  `pose_jump` are things a viewer would notice.

Each shot then has three kinds of line:

```
- shot 2 'slide' 4.00 s-8.00 s (frames 120-240): camera on 'crate' from front, 3.79 m away, ...
    in the picture: 'crate' takes 40%-69% of the height and 17%-30% of the width, goes from
        (0.50, 0.41) to (0.50, 0.36); all of it shows; nothing is in the way
    camera: stands at (1.35, -3.71, 1.01) and turns at up to 10 deg/s
    action: 'crate' moves 1.55 m to (0.95, -1.50, 0.00) over 4.50 s-6.50 s
```

The numbers are measured from the solved film, not repeated from the script. If you asked for
`fill=0.4` and the subject grows to 69%, it moved towards a camera that stands still.

## Habits that work

- Place by relation, not by coordinate: `right_of="cabinet", gap=0.8`. Sizes are taken from the
  models, so nothing overlaps by accident.
- Let the camera follow. `follow="aim"` (the default) for a subject crossing the picture,
  `follow="ride"` to travel beside it, `follow="lock"` only when the subject stays put.
- `fill` is the share of the picture the subject takes, by height or width, whichever is reached
  first. It includes everything the subject's clips swing out (an open door, a raised lid).
- Change the side by 30 degrees or more across a cut, or change the size clearly. Otherwise use
  `blend=` and do not cut.
- To go from one subject to another without a cut, stand them near each other and glide:
  `cam(on="next", blend=1, arc=0.15)`. The glide keeps the camera's motion going through the join,
  and `glide_lost` warns if on the way the picture holds neither subject.
- Play clips in the order they were made for: `door_open` before `door_shut`.
- A shot with no `cam()` carries on from the one before. Use it to add action without a cut.

## What Scena does not do

It does not make models, textures or clips. Sculta makes shapes, Patina textures them, BoneDry gives
them clips. Scena stages and films what they made.
