"""Run inside Blender by `scena render`: draws a film .glb through its own camera.

    blender -b --factory-startup -P film.py -- film.glb <fps> <frames> <aspect> <ground m> <height px>
        <samples, 0 = default> <eevee|cycles> <video.mp4 or -> <strip.png or -> <rows: "0,30,60;61,90">

The .glb holds everything that moves, on one clock, and a camera called FilmCamera. This script adds
only what a .glb cannot carry: a floor, a sky and a sun, placed as `scena check` draws them.
"""
import math
import os
import sys
import tempfile
import time

import bpy
import mathutils
import numpy as np

argv = sys.argv[sys.argv.index("--") + 1:]
glb = argv[0]
fps, frames, aspect, ground = float(argv[1]), int(argv[2]), float(argv[3]), float(argv[4])
height, samples, engine = int(argv[5]), int(argv[6]), argv[7]
video = None if argv[8] == "-" else argv[8]
strip = None if argv[9] == "-" else argv[9]
rows = [[int(f) for f in row.split(",") if f] for row in argv[10].split(";") if row]

bpy.ops.wm.read_factory_settings(use_empty=True)
scene = bpy.context.scene
scene.render.fps = int(round(fps))
scene.render.fps_base = 1.0
bpy.ops.import_scene.gltf(filepath=glb)

cams = [o for o in scene.objects if o.type == "CAMERA"]
if not cams:
    sys.exit("the file has no camera")
cam = next((o for o in cams if o.name.startswith("FilmCamera")), cams[0])
scene.camera = cam
cam.data.clip_start = 0.05
cam.data.clip_end = 2000.0
# The importer's helper shapes for bones must not be drawn.
for o in scene.objects:
    if any(c.name.startswith("glTF_not_exported") for c in o.users_collection):
        o.hide_render = True

# Film time 0 is where the camera's own track starts.
base = 0.0
if bpy.data.actions:
    base = min(a.frame_range[0] for a in bpy.data.actions)
scene.frame_start = int(round(base))
scene.frame_end = int(round(base)) + frames

width = int(round(height * aspect / 2.0)) * 2
scene.render.resolution_x, scene.render.resolution_y = width, height - height % 2
scene.render.resolution_percentage = 100

if ground > 0:
    bpy.ops.mesh.primitive_plane_add(size=ground, location=(0, 0, 0))
    floor = bpy.context.active_object
    floor.name = "Floor"
    mat = bpy.data.materials.new("Floor")
    mat.use_nodes = True
    bsdf = mat.node_tree.nodes.get("Principled BSDF")
    if bsdf:
        bsdf.inputs["Base Color"].default_value = (0.36, 0.36, 0.355, 1)
        bsdf.inputs["Roughness"].default_value = 0.92
    floor.data.materials.append(mat)

# The same light as the quick pictures: from the front left, above.
toward_light = mathutils.Vector((-0.45, -0.60, 0.70)).normalized()
sun = bpy.data.objects.new("Sun", bpy.data.lights.new("Sun", "SUN"))
scene.collection.objects.link(sun)
sun.data.energy = 3.0
sun.data.angle = math.radians(2.5)
sun.rotation_euler = (-toward_light).to_track_quat("-Z", "Y").to_euler()
world = bpy.data.worlds.new("World")
scene.world = world
world.use_nodes = True
bg = world.node_tree.nodes["Background"]
bg.inputs[0].default_value = (0.62, 0.72, 0.86, 1)
bg.inputs[1].default_value = 0.6

if engine == "cycles":
    scene.render.engine = "CYCLES"
    scene.cycles.samples = samples or 48
    scene.cycles.use_denoising = True
else:
    for name in ("BLENDER_EEVEE_NEXT", "BLENDER_EEVEE"):
        try:
            scene.render.engine = name
            break
        except TypeError:
            pass
    try:
        scene.eevee.taa_render_samples = samples or 16
    except Exception:
        pass
scene.view_settings.view_transform = "Standard"

started = time.time()
if strip:
    scene.render.image_settings.file_format = "PNG"
    tmp = tempfile.mkdtemp(prefix="scena_", dir=os.path.dirname(strip) or None)
    cols = max(len(r) for r in rows)
    bands = []
    for r, picks in enumerate(rows):
        tiles = []
        for i, f in enumerate(picks):
            scene.frame_set(int(round(base)) + f)
            path = os.path.join(tmp, "r%02d_f%02d.png" % (r, i))
            scene.render.filepath = path
            bpy.ops.render.render(write_still=True)
            img = bpy.data.images.load(path)
            px = np.empty(img.size[0] * img.size[1] * 4, dtype=np.float32)
            img.pixels.foreach_get(px)
            px = px.reshape(img.size[1], img.size[0], 4).copy()
            px[:, -3:, :3] = 0.13                       # a dark line between frames
            px[:, :, 3] = 1.0
            tiles.append(px)
            bpy.data.images.remove(img)
            os.remove(path)
        while len(tiles) < cols:                        # a short row is padded so the rows line up
            blank = np.zeros_like(tiles[0])
            blank[:, :, :3] = 0.13
            blank[:, :, 3] = 1.0
            tiles.append(blank)
        band = np.concatenate(tiles, axis=1)
        band[:3, :, :3] = 0.13                          # and under each row (pixel rows run bottom to top)
        bands.append(band)
    os.rmdir(tmp)
    sheet = np.concatenate(bands[::-1], axis=0)         # the first shot on top
    result = bpy.data.images.new("strip", width=sheet.shape[1], height=sheet.shape[0], alpha=False)
    result.pixels.foreach_set(sheet.ravel())
    result.filepath_raw = strip
    result.file_format = "PNG"
    result.save()
    print("FILM strip %s: %d row%s (one per shot), up to %d frames each, %d x %d px a frame"
          % (strip, len(rows), "" if len(rows) == 1 else "s", cols, width, scene.render.resolution_y))

if video:
    settings = scene.render.image_settings
    if hasattr(settings, "media_type"):
        settings.media_type = "VIDEO"
    settings.file_format = "FFMPEG"
    ff = scene.render.ffmpeg
    ff.format = "MPEG4"
    ff.codec = "H264"
    ff.constant_rate_factor = "HIGH"
    ff.audio_codec = "NONE"
    scene.render.filepath = video
    bpy.ops.render.render(animation=True)
    print("FILM video %s: %d frames at %g fps (%.2f s), %d x %d px"
          % (video, frames + 1, fps, frames / fps, width, scene.render.resolution_y))

textures = len({i.name.split(".")[0] for i in bpy.data.images if i.type == "IMAGE" and i.name != "strip"})
print("FILM drawn with %s: %d objects with meshes, %d textures, %.1f s of drawing"
      % (scene.render.engine, len([o for o in scene.objects if o.type == "MESH" and not o.hide_render]) - (1 if ground > 0 else 0),
         textures, time.time() - started))
