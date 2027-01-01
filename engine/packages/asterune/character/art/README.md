# Default mannequin

The mesh and movement clips come from [Quaternius’s Universal Animation Library, Standard 1.0](https://store.godotengine.org/asset/quaternius/universal-animation-library/) under [CC0 1.0](https://creativecommons.org/publicdomain/zero/1.0/). The source file was `AnimationLibrary_Godot_Standard.glb`.

`default-rig.glb` contains the gray shell and black joints in metres, facing −Z. The first frame of `Idle_Loop` sets the standing bind pose. The rig is scaled to 1.4 m, with finger weights combined at each hand. In the shell, 42 pairs of triangles are split along the other diagonal, where the source's split left a sliver standing off the smooth surface. The nape uses four adjoining triangles in place of an overlapping pair and its neighbours. Six vertices along the back of the neck follow the surrounding shell to soften the crease above the shoulder blades. The 22 bone names match the sensor objects in `Body.json`. To refresh the mesh and skin blobs after editing the art, run the following from the workspace root.

```sh
cargo run -p asterune-engine --features examples --example character_body_scene
```

The editable clips live in `scenes/Animations.json`. They use joint transforms relative to the standing pose. Movement handles travel, so the clips play in place. The graph blends `Walk_Loop` and `Sprint_Loop` by speed. Each foot lands at the same phase in both clips. The jump uses trimmed takeoff and landing clips, with `Jump_Loop` between them. Swimming blends treading and forward strokes. The first dance variant uses `Dance_Loop`. Wave and climb were authored for this rig. Other emotes reuse the existing tracks.
