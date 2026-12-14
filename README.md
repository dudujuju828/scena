# Scena

A small language for scenes and camera work, made to be written by an AI.

A script names objects from a library, says where they stand relative to each other, and describes
shots: what the camera follows, from where, and what moves. Scena works out the camera's path,
measures the result on every frame, and writes one `.glb` that any engine or 3D program can play.

```
set   = scene()
      | add("cabinet", "Cabinet_Wooden_Door_Drawer")
      | add("crate", "Crate_Wooden_Lidded", right_of="cabinet", gap=0.8)
      | add("tree", "Tree_Broadleaf_Basic", behind="cabinet", gap=1.2, shift=(1.5, 0))

wide  = shot(4, name="wide")
      | cam(on=["cabinet", "crate"], from="front_left", fill=0.5)
      | orbit(35)
      | play("cabinet", "door_open", at=1)

slide = shot(4, name="slide")
      | cam(on="crate", from="front", fill=0.4)
      | move("crate", by=(-0.4, -1.5), at=0.5, dur=2)
      | play("crate", "open", at=2.6)

out   = set | film([wide, slide])
```

The camera is never keyed by hand. `cam(on="crate")` is a rule, and the crate can then be moved
anywhere: the camera keeps it framed. `follow="aim"` stands still and turns, `follow="ride"` travels
with the subject, `follow="lock"` does not move.

## A film from a script

[examples/follow.scena](examples/follow.scena) is twenty lines: a crate slides across a yard while the
camera rides with it, the camera glides out to hold the crate and a cabinet as they open, then cuts
high and wide. Scena checks it in about 15 ms and draws this sheet of what its camera sees, one row
per shot:

![What the film's camera sees, drawn by Scena's own check](docs/follow_sheet.png)

The same twelve frames drawn by Blender from the `.glb` that `scena build` wrote:

![The same frames, drawn by Blender](docs/follow_blender_strip.png)

## Why it suits an AI

- **One screen of language.** `scena spec` prints all of it.
- **Nothing is ignored.** An unknown step, option, object or clip is an error that names the nearest
  match. Nothing is clamped or cut short in silence.
- **It measures what it filmed.** Every frame is checked from the camera that will film it: how much
  of the picture the subject takes, whether all of it shows, whether anything stands in the way,
  whether the camera passes through an object, whether two things overlap. A wrong shot is refused
  with the fix, before anything is written.
- **It is fast.** A check is a few milliseconds once the models are loaded; the report comes with
  pictures from the film's own camera and a plan from above, drawn by a built-in renderer in tens of
  milliseconds. Blender is only needed for the finished look.
- **It has an object list.** `scena objects` lists every model in the library folders with its size
  and the clips it can play, so a scene is planned from real sizes.

## Commands

```
scena spec                               the whole language
scena objects [words]                    the objects a script may add
scena check  film.scena [--pictures DIR] numbers; pictures only when asked
scena build  film.scena -o film.glb      one .glb: objects, motion, camera
scena frame  film.scena --at 2.5 -o f.png   one larger picture of one moment
scena render film.scena -o film.mp4 [--strip strip.png]   the finished look, through Blender
scena serve                              MCP server on stdin/stdout
```

Exit codes: 0 fine, 2 the script is wrong, 3 the checks refused the film.

## What is written

One `.glb`, Y up, in metres:

- every object with its own meshes, materials and textures, under a node with the name the script
  gave it;
- one animation, `film`, holding the objects' travel, their clips placed on the film's clock, and the
  camera's path. A cut is two camera keys a millisecond apart;
- one camera, `FilmCamera`.

## Set-up

Put `scena.json` beside the program:

```json
{
  "libraries": ["D:/Models"],
  "blender": "C:/Program Files/Blender Foundation/Blender 5.1/blender.exe"
}
```

`libraries` are folders searched for `.glb` files. A folder holding a `model.json` is one object (its
files are under `model/`); any other `.glb` is an object named by its file. `blender` is only used by
`render`. The environment variables `SCENA_LIBRARY` and `SCENA_BLENDER` do the same.

The scripts in `examples/` name models from the author's own library. To run them, point `libraries`
at a folder of your own `.glb` files and change the names, or give `add()` the path to a `.glb`.

As an MCP server:

```json
{ "mcpServers": { "scena": { "type": "stdio", "command": "C:/path/to/scena.exe", "args": ["serve"] } } }
```

## Building

```
cargo build --release
cargo test --release
```

Scena has no dependencies. The PNG, JPEG, JSON, glTF and ray-tracing code is taken from Patina, by the
same author.

## Limits of this version

- One lens per film (glTF cannot animate the angle of view).
- A move or a turn must end inside its shot. A clip may run on into the next.
- Objects turn about the upright axis only.
- The quick pictures show base colour textures, flat shading and floor shadows. They are for checking
  the shot, not the look.
- Sight lines are tested against objects in their rest pose.

## Licence

MIT. See [LICENSE](LICENSE).
