"""A cube whose shape key `Tall` lifts its top by a metre, shown twice by an
array modifier, saved as the file named after `--`."""

import sys

import bpy

bpy.ops.wm.read_factory_settings(use_empty=True)
bpy.ops.mesh.primitive_cube_add(size=1)
cube = bpy.context.object
cube.shape_key_add(name="Basis")
tall = cube.shape_key_add(name="Tall")
for point in tall.data:
    if point.co.z > 0:
        point.co.z += 1
tall.value = 0.5
array = cube.modifiers.new("Twice", "ARRAY")
array.count = 2
array.use_relative_offset = False
array.use_constant_offset = True
array.constant_offset_displace = (3, 0, 0)
bpy.ops.wm.save_as_mainfile(filepath=sys.argv[-1])
