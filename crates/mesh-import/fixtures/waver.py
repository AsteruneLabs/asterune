import bpy, math, sys
out = sys.argv[sys.argv.index("--") + 1]
bpy.ops.wm.read_factory_settings(use_empty=True)
bpy.ops.object.armature_add(enter_editmode=True, location=(0, 0, 0))
arm = bpy.context.object
arm.name = "Armature"
eb = arm.data.edit_bones
hips = eb[0]; hips.name = "Hips"; hips.head = (0, 0, 1); hips.tail = (0, 0, 1.3)
spine = eb.new("Spine"); spine.head = (0, 0, 1.3); spine.tail = (0, 0, 1.8); spine.parent = hips
armb = eb.new("RightArm"); armb.head = (0, 0, 1.7); armb.tail = (0.6, 0, 1.7); armb.parent = spine
bpy.ops.object.mode_set(mode='OBJECT')
for name, loc, size in [("HipsBox", (0, 0, 1.15), (0.4, 0.25, 0.3)), ("SpineBox", (0, 0, 1.55), (0.45, 0.25, 0.5)), ("ArmBox", (0.3, 0, 1.7), (0.6, 0.15, 0.15))]:
    bpy.ops.mesh.primitive_cube_add(location=loc)
    ob = bpy.context.object; ob.name = name; ob.scale = (size[0]/2, size[1]/2, size[2]/2)
    bpy.ops.object.transform_apply(scale=True)
    bone = {"HipsBox": "Hips", "SpineBox": "Spine", "ArmBox": "RightArm"}[name]
    vg = ob.vertex_groups.new(name=bone); vg.add(list(range(len(ob.data.vertices))), 1.0, 'REPLACE')
    mod = ob.modifiers.new("Armature", 'ARMATURE'); mod.object = arm
    ob.parent = arm
bpy.context.view_layer.objects.active = arm
bpy.ops.object.mode_set(mode='POSE')
pb = arm.pose.bones
scene = bpy.context.scene
scene.frame_start, scene.frame_end = 1, 31
for frame in range(1, 32, 5):
    t = (frame - 1) / 30.0
    pb["Hips"].location = (0, 0.1 * math.sin(t * math.tau), 0)
    pb["Hips"].keyframe_insert("location", frame=frame)
    for b in pb: b.rotation_mode = 'XYZ'
    pb["Spine"].rotation_euler = (0, 0.3 * math.sin(t * math.tau), 0)
    pb["Spine"].keyframe_insert("rotation_euler", frame=frame)
    pb["RightArm"].rotation_euler = (0, 0, 0.8 * math.sin(t * math.tau))
    pb["RightArm"].keyframe_insert("rotation_euler", frame=frame)
arm.animation_data.action.name = "Wave"
bpy.ops.object.mode_set(mode='OBJECT')
bpy.ops.export_scene.gltf(filepath=out, export_format='GLB', export_animations=True, export_skins=True)
print("WROTE", out)
