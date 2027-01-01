use super::SeenObjects;
use glam::Vec3;

use crate::instance::{ComponentClass, InstanceComponent};
use crate::place;
use crate::scripting::tests::{host, run_checked};
use crate::world::World;

#[test]
fn geometry_part_texture_preserved_on_edit() {
    let (_world, host) = host();
    run_checked(
        &host,
        r#"
            local part = Object.block()
            part:GetComponent(Geometry).Size = Vector3.new(4, 4, 4)
            part:GetComponent(Geometry):MakeEditable()
            part.Parent = world
            local look = part:GetComponent(Renderable)
            assert(look.TextureId == "", "a new part wears nothing")

            look.TextureId = "asset://images/earth/albedo.png"
            assert(look.TextureId == "asset://images/earth/albedo.png", "the picture did not stick")

            local mesh = part:GetComponent(Geometry):GetMesh()
            mesh:ExtrudeFaces(mesh:GetFacesFacing(Vector3.new(0, 1, 0)), 2)
            assert(look.TextureId == "asset://images/earth/albedo.png",
                "editing the mesh took the picture off")

            -- The picture is the Renderable's, whatever its Geometry holds.
            local plain = Object.block()
            plain.Parent = world
            plain:GetComponent(Renderable).TextureId = "asset://images/earth/albedo.png"
            plain:GetComponent(Geometry):MakeEditable()
            assert(plain:GetComponent(Renderable).TextureId == "asset://images/earth/albedo.png",
                "making the mesh editable kept the picture")
            "#,
        "geometry-texture",
    );
}

#[test]
fn script_edits_part_mesh_in_place() {
    let (world, host) = host();
    run_checked(
        &host,
        r#"
            local part = Object.block()
            part.Name = "Plinth"
            part:GetComponent(Geometry).Size = Vector3.new(1.12, 1.12, 1.12)
            part:RemoveComponent(RigidBody)
            part:GetComponent(Geometry):MakeEditable()
            part.Parent = world

            local mesh = part:GetComponent(Geometry):GetMesh()
            local top = mesh:GetFacesFacing(Vector3.new(0, 1, 0))
            assert(#top == 1, "a box has one top face, got " .. #top)
            mesh:InsetFaces(top, 0.28)
            mesh:ExtrudeFaces(top, 0.56)

            assert(mesh.FaceCount == 14, "expected 14 faces, got " .. mesh.FaceCount)
            local volume = mesh:GetVolume()
            assert(math.abs(volume - 1.58054) < 0.001, "expected 1.58 m³ of volume, got " .. volume)
            assert(mesh:IsClosed(), "the solid has to stay closed")
            assert(part:GetComponent(Geometry).FaceCount == 14 and part:GetComponent(Geometry).VertexCount == mesh.VertexCount)
            "#,
        "model",
    );

    let world = world.borrow();
    let ids = world.instances().component_ids(ComponentClass::Object);
    let part = ids
        .iter()
        .filter_map(|id| world.seen_id(*id))
        .find(|part| part.name == "Plinth")
        .expect("the part is in the world");
    let geometry = part.geometry.as_ref().expect("a geometry part has a mesh");
    assert_eq!(geometry.mesh().face_count(), 14);
    assert_eq!(geometry.triangle_count(), geometry.baked().triangle_count());
    assert!((geometry.extent() - Vec3::new(1.12, 1.68, 1.12)).length() < 1.0e-3);
    assert!(
        geometry.baked().hull.len() >= 4,
        "the collider hull was built"
    );
}

#[test]
fn set_mesh_applies_loose_mesh() {
    let (world, host) = host();
    run_checked(
        &host,
        r#"
            local part = Object.block()
            part.Name = "Ridge"
            part:RemoveComponent(RigidBody)
            part:GetComponent(Geometry):MakeEditable()
            part.Parent = world

            local mesh = Mesh.new()
            local near, far = {}, {}
            for step = 0, 50 do
                near[step] = mesh:AddVertex(Vector3.new(step, 0, 0))
                far[step] = mesh:AddVertex(Vector3.new(step, 0, 4))
            end
            for step = 0, 49 do
                mesh:AddFace({ near[step], near[step + 1], far[step + 1], far[step] })
            end
            assert(part:GetComponent(Geometry).FaceCount == 6, "the part is still a box until it is given the mesh")

            part:GetComponent(Geometry):SetMesh(mesh)
            assert(part:GetComponent(Geometry).FaceCount == 50, "expected the strip, got " .. part:GetComponent(Geometry).FaceCount)
            assert(part:GetComponent(Geometry).VertexCount == 102, "expected 102 vertices, got " .. part:GetComponent(Geometry).VertexCount)
            assert(math.abs(part:GetComponent(Geometry).Size.X - 50) < 0.01, "got " .. tostring(part:GetComponent(Geometry).Size))
            assert(math.abs(part:GetComponent(Geometry).Size.Z - 4) < 0.01, "got " .. tostring(part:GetComponent(Geometry).Size))

            part:GetComponent(Geometry):GetMesh():SetSmooth(false)
            "#,
        "set mesh",
    );

    let world = world.borrow();
    let ids = world.instances().component_ids(ComponentClass::Object);
    let part = ids
        .iter()
        .filter_map(|id| world.seen_id(*id))
        .find(|part| part.name == "Ridge")
        .expect("the part is in the world");
    let geometry = part.geometry.as_ref().expect("a geometry part has a mesh");
    assert_eq!(geometry.mesh().face_count(), 50);
    assert!((geometry.scale_for(part.size) - glam::Vec3::ONE).length() < 1.0e-4);
}

#[test]
fn face_normals_are_kept_through_bake() {
    let (world, host) = host();
    run_checked(
        &host,
        r#"
            local part = Object.block()
            part.Name = "Tilted"
            part:RemoveComponent(RigidBody)
            part:GetComponent(Geometry):MakeEditable()
            part.Parent = world

            local mesh = Mesh.new()
            local a = mesh:AddVertex(Vector3.new(0, 0, 0))
            local b = mesh:AddVertex(Vector3.new(1, 0, 0))
            local c = mesh:AddVertex(Vector3.new(0, 0, 1))
            local face = mesh:AddTriangle(a, c, b)
            assert(#mesh:GetFaceNormals(face) == 0, "a new face takes its normals from the surface")
            local tilted = Vector3.new(1, 1, 0).Unit
            mesh:SetFaceNormals(face, { tilted, tilted, tilted })
            assert((mesh:GetFaceNormals(face)[2] - tilted).Magnitude < 1e-5)
            assert(not pcall(function() mesh:SetFaceNormals(face, { tilted }) end), "one a corner")
            mesh:SetSmooth(true)
            part:GetComponent(Geometry):SetMesh(mesh)
            "#,
        "face normals",
    );
    let world = world.borrow();
    let ids = world.instances().component_ids(ComponentClass::Object);
    let part = ids
        .iter()
        .filter_map(|id| world.seen_id(*id))
        .find(|part| part.name == "Tilted")
        .expect("the part is in the world");
    let baked = part.geometry.as_ref().expect("a geometry part").baked();
    let tilted = glam::Vec3::new(1.0, 1.0, 0.0).normalize();
    for vertex in &baked.vertices {
        assert!(
            (glam::Vec3::from(vertex.normal) - tilted).length() < 1.0e-4,
            "{:?}",
            vertex.normal
        );
    }
}

#[test]
fn set_mesh_rejects_empty_mesh() {
    let (_world, host) = host();
    run_checked(
        &host,
        r#"
            local part = Object.block()
            part:GetComponent(Geometry):MakeEditable()
            part.Parent = world
            local ok, message = pcall(function()
                part:GetComponent(Geometry):SetMesh(Mesh.new())
            end)
            assert(not ok, "an empty mesh has to be refused")
            assert(string.find(tostring(message), "empty") ~= nil, "got " .. tostring(message))
            assert(part:GetComponent(Geometry).FaceCount == 6, "the part keeps the mesh it had")
            "#,
        "empty mesh",
    );
}

#[test]
fn subtraction_result_editable() {
    let (_world, host) = host();
    run_checked(
        &host,
        r#"
            local wall = Object.block()
            wall:GetComponent(Geometry).Size = Vector3.new(10, 10, 1)
            wall.Position = Vector3.new(0, 5, 0)
            wall:RemoveComponent(RigidBody)
            wall.Parent = world

            local cutter = Object.block()
            cutter:GetComponent(Geometry).Size = Vector3.new(3, 6, 4)
            cutter.Position = Vector3.new(0, 3, 0)
            cutter.Parent = world

            local doorway = wall:Subtract({ cutter })
            assert(doorway.ClassName == "Object", "got " .. doorway.ClassName)
            assert(doorway:GetComponent(Geometry).CanSeparate, "a fresh boolean remembers what it was made of")
            local volume = doorway:GetComponent(Geometry):GetMesh():GetVolume()
            assert(math.abs(volume - 82) < 0.5, "expected 82 m of volume, got " .. volume)

            doorway:GetComponent(Geometry):GetMesh():SetSmooth(false)
            assert(not doorway:GetComponent(Geometry).CanSeparate, "an edited mesh is not a union any more")
            "#,
        "subtract",
    );
}

#[test]
fn separate_restores_operands() {
    let (world, host) = host();
    run_checked(
        &host,
        r#"
            local first = Object.block()
            first.Name = "Left"
            first:GetComponent(Geometry).Size = Vector3.new(4, 4, 4)
            first.Parent = world

            local second = Object.block()
            second.Name = "Right"
            second:GetComponent(Geometry).Size = Vector3.new(4, 4, 4)
            second.Position = Vector3.new(3, 0, 0)
            second.Parent = world

            local joined = first:Union({ second })
            assert(joined.Name == "Left", "the result keeps the subject's name")
            assert(joined.Parent == world, "and its place in the tree")

            local parts = joined:Separate()
            assert(#parts == 2, "expected both back, got " .. #parts)
            assert(parts[1].Name == "Left" and parts[2].Name == "Right")
            assert(parts[2].Position.X == 3, "and where they were")
            assert(parts[1].Parent == world)
            "#,
        "separate",
    );
    let world = world.borrow();
    let ids = world.instances().component_ids(ComponentClass::Object);
    let names: Vec<String> = ids
        .iter()
        .filter_map(|id| world.seen_id(*id).map(|part| part.name.clone()))
        .collect();
    assert_eq!(names.iter().filter(|name| *name == "Left").count(), 1);
    assert_eq!(names.iter().filter(|name| *name == "Right").count(), 1);
}

#[test]
fn part_converts_to_editable_losslessly() {
    let (_world, host) = host();
    run_checked(
        &host,
        r#"
            local ramp = Object.block()
            ramp.Name = "Ramp"
            ramp:GetComponent(Geometry).Shape = Enum.Shape.Wedge
            ramp:GetComponent(Geometry).Size = Vector3.new(8, 4, 6)
            ramp:RemoveComponent(RigidBody)
            ramp.Parent = world
            local marker = Object.block()
            marker.Name = "Marker"
            marker.Parent = ramp

            -- The Object is edited in place: the same Object, its own mesh now.
            ramp:GetComponent(Geometry):MakeEditable()
            assert(ramp.Name == "Ramp" and (not ramp:HasComponent(RigidBody)))
            assert(ramp:GetComponent(Geometry).Size.X == 8, "the size came across")
            assert(#ramp:GetChildren() == 1, "and so did the children")
            assert(ramp:GetComponent(Geometry):GetMesh().FaceCount == 5, "a wedge is five faces")
            assert(ramp.Parent == world)
            "#,
        "make-editable",
    );
}

#[test]
fn direct_edits_preserve_ids() {
    let (_world, host) = host();
    run_checked(
        &host,
        r#"
            local part = Object.block()
            part:GetComponent(Geometry).Size = Vector3.new(4, 4, 4)
            part:GetComponent(Geometry):MakeEditable()
            part.Parent = world
            local mesh = part:GetComponent(Geometry):GetMesh()

            local edge = mesh:GetEdges()[1]
            local faces = mesh:GetFacesAlongEdge(edge)
            assert(#faces == 2, "an edge of a solid has two faces")
            local before = #mesh:GetFaceVertices(faces[1])
            mesh:SplitEdge(edge, 0.5)
            assert(mesh.VertexCount == 9, "expected 9 vertices, got " .. mesh.VertexCount)
            assert(#mesh:GetFaceVertices(faces[1]) == before + 1, "the face id still means that face")

            local top = mesh:GetFacesFacing(Vector3.new(0, 1, 0))[1]
            local corners = mesh:GetFaceVertices(top)
            local other = mesh:CutFace(top, corners[1], corners[3])
            assert(#mesh:GetFaceVertices(top) + #mesh:GetFaceVertices(other) == #corners + 2)

            local faceCount = mesh.FaceCount
            mesh:MergeVertices({ corners[1], corners[2] })
            assert(mesh.FaceCount <= faceCount)

            local before = mesh:GetVolume()
            mesh:BevelEdges(mesh:GetSharpEdges(20), 0.2, 2)
            assert(mesh.FaceCount > 6, "a bevel adds faces")
            local volume = mesh:GetVolume()
            assert(volume > 0 and volume < before, "a bevel only removes material: " .. volume)
            assert(volume > before - 2, "and not much of it: " .. volume)
            "#,
        "edits",
    );
}

#[test]
fn loose_mesh_builds_and_combines() {
    let (_world, host) = host();
    run_checked(
        &host,
        r#"
            local mesh = Mesh.new()
            local a = mesh:AddVertex(Vector3.new(0, 0, 0))
            local b = mesh:AddVertex(Vector3.new(1, 0, 0))
            local c = mesh:AddVertex(Vector3.new(0, 1, 0))
            mesh:AddTriangle(a, b, c)
            assert(mesh.FaceCount == 1 and mesh.VertexCount == 3)
            assert(mesh:GetFaceNormal(0).Z > 0.99, "wound counter-clockwise faces +Z")

            local box = Mesh.box(Vector3.new(4, 4, 4))
            box:Intersect(Mesh.ball(Vector3.new(5, 5, 5)))
            local volume = box:GetVolume()
            assert(volume < 64 and volume > 50, "a ball trims a cube's corners: " .. volume)

            local ball = Object.block()
            ball:GetComponent(Geometry).Shape = Enum.Shape.Ball
            ball:GetComponent(Geometry).Size = Vector3.new(4, 4, 4)
            ball.Parent = world
            local surface = Mesh.fromObject(ball)
            assert(surface.FaceCount > 100, "a ball is a lot of faces: " .. surface.FaceCount)
            "#,
        "loose",
    );
}

#[test]
fn slice_returns_other_half() {
    let (_world, host) = host();
    run_checked(
        &host,
        r#"
            local mesh = Mesh.box(Vector3.new(4, 4, 4))
            local other = mesh:Slice(Vector3.new(0, 0, 0), Vector3.new(0, 1, 0))
            assert(mesh:FillHoles() == 1 and other:FillHoles() == 1)
            assert(math.abs(mesh:GetVolume() - 32) < 0.1, mesh:GetVolume())
            assert(math.abs(other:GetVolume() - 32) < 0.1, other:GetVolume())
            "#,
        "slice",
    );
}

#[test]
fn invalid_operations_report_reason() {
    let (_world, host) = host();
    run_checked(
        &host,
        r#"
            local function fails(f)
                local ok, message = pcall(f)
                assert(not ok, "that should not have worked")
                return tostring(message)
            end

            local part = Object.block()
            part:GetComponent(Geometry).Size = Vector3.new(4, 4, 4)
            part.Parent = world
            assert(string.find(fails(function() return part:GetComponent(Geometry):GetMesh() end), "MakeEditable"))
            assert(string.find(fails(function() return part:Separate() end), "CSG history"))

            local cutter = Object.block()
            cutter:GetComponent(Geometry).Size = Vector3.new(10, 10, 10)
            cutter.Parent = world
            assert(string.find(fails(function() return part:Subtract({ cutter }) end), "empty"))

            local mesh = Mesh.box(Vector3.new(2, 2, 2))
            assert(string.find(fails(function() return mesh:GetFaceNormal(99) end), "no face 99"))

            local shaped = Object.block()
            shaped.Parent = world
            shaped:GetComponent(Geometry):MakeEditable()
            assert(string.find(
                fails(function() shaped:GetComponent(Geometry).Shape = Enum.Shape.Ball end),
                "mesh Geometry"
            ))
            assert(string.find(fails(function() return mesh:AddTriangle(0, 0, 1) end), "repeats a vertex"))
            "#,
        "errors",
    );
}

#[test]
fn mesh_handle_edits_apply_to_part() {
    let (_world, host) = host();
    run_checked(
        &host,
        r#"
            local part = Object.block()
            part:GetComponent(Geometry).Size = Vector3.new(4, 4, 4)
            part:GetComponent(Geometry):MakeEditable()
            part.Parent = world

            local first = part:GetComponent(Geometry):GetMesh()
            local second = part:GetComponent(Geometry):GetMesh()
            first:ExtrudeFaces(first:GetFacesFacing(Vector3.new(0, 1, 0)), 2)
            assert(second.FaceCount == first.FaceCount)
            assert(part:GetComponent(Geometry).FaceCount == first.FaceCount)

            local copy = first:Clone()
            copy:ExtrudeFaces(copy:GetFacesFacing(Vector3.new(0, 1, 0)), 2)
            assert(copy:GetVolume() > first:GetVolume())
            "#,
        "handles",
    );
}

#[test]
fn mesh_edits_coalesce_and_defer_collision_updates() {
    let (world, host) = host();
    run_checked(
        &host,
        r#"
            local part = Object.block()
            part.Name = "Batch"
            part:GetComponent(Geometry).Size = Vector3.new(4, 4, 4)
            part:GetComponent(Geometry):MakeEditable()
            part.Parent = world
            local mesh = part:GetComponent(Geometry):GetMesh()
            local before = mesh:GetVertexPosition(0)

            -- A failing transaction changes nothing.
            local ok = pcall(function()
                mesh:Edit(function(working)
                    working:SetVertexPosition(0, Vector3.new(9, 9, 9))
                    error("changed my mind")
                end)
            end)
            assert(not ok and mesh:GetVertexPosition(0) == before)

            -- One that finishes lands at once.
            local count = mesh.VertexCount
            mesh:Edit(function(working)
                for vertex = 0, working.VertexCount - 1 do
                    working:SetVertexPosition(vertex, working:GetVertexPosition(vertex) * 2)
                end
            end)
            assert(mesh:GetVertexPosition(0) == before * 2)

            -- Bulk reads and writes, as Vector3s or a buffer of f32 triples.
            local positions = mesh:GetVertexPositions()
            assert(#positions == count and positions[1] == before * 2)
            local tail = mesh:GetVertexPositions(1, 2)
            assert(#tail == 2 and tail[1] == positions[2])
            local bytes = mesh:GetVertexBuffer(0, 1)
            assert(buffer.len(bytes) == 12 and buffer.readf32(bytes, 0) == (before * 2).X)
            local moved = buffer.create(24)
            buffer.writef32(moved, 0, 1) buffer.writef32(moved, 4, 2) buffer.writef32(moved, 8, 3)
            buffer.writef32(moved, 12, 4) buffer.writef32(moved, 16, 5) buffer.writef32(moved, 20, 6)
            mesh:SetVertexPositions(0, moved)
            assert(mesh:GetVertexPosition(1) == Vector3.new(4, 5, 6))
            mesh:SetVertexPositions(2, { Vector3.new(7, 8, 9) })
            assert(mesh:GetVertexPosition(2) == Vector3.new(7, 8, 9))
            assert(not pcall(function() mesh:SetVertexPositions(count, { Vector3.zero }) end))

            -- Collisions can keep their shape while the mesh changes.
            assert(mesh.CollisionUpdates == true)
            mesh.CollisionUpdates = false
            mesh:Translate(Vector3.new(0, 1, 0))
            assert(not pcall(function() return Mesh.box().CollisionUpdates end))
            "#,
        "mesh-batch",
    );
    let key = |world: &World| {
        let part = world
            .seen()
            .find(|part| part.name == "Batch")
            .expect("the part");
        let geometry = part.geometry.as_ref().expect("geometry");
        (geometry.collision_key(), geometry.baked().key)
    };
    let (collision, visual) = key(&world.borrow());
    assert_ne!(
        collision, visual,
        "collisions kept the shape from before the move"
    );
    run_checked(
        &host,
        r#"world.Batch:GetComponent(Geometry):GetMesh():UpdateCollision()"#,
        "mesh-collision",
    );
    let (collision, visual) = key(&world.borrow());
    assert_eq!(collision, visual);
}

#[test]
fn part_meshes_skin_to_attachments_and_morph() {
    let (world, host) = host();
    run_checked(
        &host,
        r#"
            local part = Object.block()
            part.Name = "Arm"
            part:GetComponent(Geometry):MakeEditable()
            part:GetComponent(Geometry):SetMesh(Mesh.box(Vector3.new(4, 1, 1)))
            part.Parent = world
            local mesh = part:GetComponent(Geometry):GetMesh()
            local shoulder = Instance.new("Object")
            shoulder.Name = "Shoulder"
            shoulder.LocalPosition = Vector3.new(-2, 0, 0)
            shoulder.Parent = part
            local elbow = Instance.new("Object")
            elbow.Name = "Elbow"
            elbow.LocalPosition = Vector3.new(0, 0, 0)
            elbow.Parent = part
            mesh:BindSkin({ shoulder, elbow })
            assert(#mesh:GetSkinBones() == 2)
            mesh:AutoSkin()

            -- The far end follows the elbow.
            local tip
            for vertex = 0, mesh.VertexCount - 1 do
                if mesh:GetVertexPosition(vertex).X > 1.9 then
                    tip = vertex
                end
            end
            mesh:SetVertexWeights(tip, { Elbow = 1 })
            local weights = mesh:GetVertexWeights(tip)
            assert(weights.Elbow == 1 and weights.Shoulder == nil)
            local rest = mesh:GetPosedVertexPosition(tip)
            assert((rest - mesh:GetVertexPosition(tip)).Magnitude < 1e-4, "at rest the mesh is as built")
            elbow.LocalPosition = Vector3.new(0, 3, 0)
            local raised = mesh:GetPosedVertexPosition(tip)
            assert(math.abs(raised.Y - rest.Y - 3) < 1e-3, tostring(raised))
            assert(not pcall(function() mesh:SetVertexWeights(tip, { Wrist = 1 }) end))
            mesh:SetVertexWeights(0, { Shoulder = 1 })
            assert(not pcall(function()
                mesh:SetSkinWeights(0, { { Elbow = 1 }, { Wrist = 1 } })
            end))
            assert(mesh:GetVertexWeights(0).Shoulder == 1, "a failed batch leaves every row unchanged")

            -- Morph targets offset vertices by their weight.
            local deltas = table.create(mesh.VertexCount, Vector3.zero)
            deltas[tip + 1] = Vector3.new(0, 0, 2)
            mesh:AddMorphTarget("Swell", deltas)
            assert(mesh:GetMorphTargets()[1] == "Swell" and mesh:GetMorphWeight("Swell") == 0)
            mesh:SetMorphWeight("Swell", 0.5)
            local swollen = mesh:GetPosedVertexPosition(tip)
            assert(math.abs(swollen.Z - raised.Z - 1) < 1e-3, tostring(swollen))
            assert(not pcall(function() mesh:SetMorphWeight("Nope", 1) end))
            assert(not pcall(function() Mesh.box():BindSkin({}) end))
            "#,
        "skin",
    );
    let world = world.borrow();
    let id = world
        .seen()
        .find(|part| part.name == "Arm")
        .expect("arm")
        .id;
    let posed = world.posed_geometry(id).expect("the arm is posed");
    let part = world.seen_id(id).unwrap();
    let baked = part.geometry.as_ref().unwrap().baked();
    assert_eq!(posed.len(), baked.vertices.len());
    assert!(
        posed
            .iter()
            .zip(&baked.vertices)
            .any(|(posed, rest)| posed.position != rest.position)
    );
    let saved = place::save_place(world.instances()).unwrap();
    let loaded = place::load_place(&saved).unwrap();
    let reloaded = loaded
        .iter()
        .find_map(|node| match &node.component {
            InstanceComponent::Object(object) if node.name == "Arm" => {
                object.geometry.as_ref()?.source.mesh().cloned()
            }
            _ => None,
        })
        .expect("the arm is saved");
    let deformation = reloaded.deformation().expect("its skin");
    assert_eq!(deformation.bones.len(), 2);
    assert_eq!(deformation.morphs[0].weight, 0.5);
}

#[test]
fn set_skin_weights_requires_dense_mesh() {
    let (_world, host) = host();
    run_checked(
        &host,
        r#"
            local ROWS = 40000
            local positions = table.create(ROWS, Vector3.zero)
            for index = 1, ROWS do
                positions[index] = Vector3.new(index % 200, index // 200, 0)
            end
            local part = Object.block()
            part.Parent = world
            local geometry = part:GetComponent(Geometry)
            geometry:MakeEditable()
            local mesh = geometry:GetMesh()
            local first, last = mesh:AddVertex(positions[1]), 0
            for index = 2, ROWS do
                last = mesh:AddVertex(positions[index])
            end
            local near, far = Instance.new("Object"), Instance.new("Object")
            near.Name, far.Name = "Near", "Far"
            near.Parent, far.Parent = part, part
            mesh:BindSkin({ near, far })
            local rows = table.create(ROWS)
            for index = 1, ROWS do
                rows[index] = { Near = 0.25, Far = 0.75 }
            end
            rows[ROWS] = { Far = 1 }
            mesh:SetSkinWeights(first, rows)
            assert(math.abs(mesh:GetVertexWeights(first).Near - 0.25) < 0.01)
            local weights = mesh:GetVertexWeights(last)
            assert(weights.Far == 1 and weights.Near == nil)
            "#,
        "dense skin",
    );
}

#[test]
fn hidden_bones_close_skin_at_joint() {
    let (world, host) = host();
    run_checked(
        &host,
        r#"
            local arm = Object.block()
            arm.Name = "Arm"
            arm:GetComponent(Geometry):MakeEditable()
            arm:GetComponent(Geometry):SetMesh(Mesh.box(Vector3.new(4, 1, 1)))
            arm.Transform = Transform.new(10, 5, 0) * Transform.Angles(0, 1, 0)
            local function bone(name, x)
                local made = Instance.new("Object")
                made.Name = name
                made.Parent = arm
                made.LocalPosition = Vector3.new(x, 0, 0)
                return made
            end
            local shoulder, elbow, hand = bone("Shoulder", -2), bone("Elbow", 1), bone("Hand", 1.5)
            local function joint(above, below, pivot)
                local made = Instance.new("Motor6D")
                made.Object0, made.Object1 = above, below
                made.C1 = Transform.new(pivot, 0, 0)
                made.C0 = above.Transform:ToObjectSpace(below.Transform) * made.C1
                made.Parent = above
            end
            joint(shoulder, elbow, -0.5)
            joint(elbow, hand, 0)
            arm.Parent = world
            local mesh = arm:GetComponent(Geometry):GetMesh()
            mesh:BindSkin({ shoulder, elbow, hand })
            for vertex = 0, mesh.VertexCount - 1 do
                local right = mesh:GetVertexPosition(vertex).X > 0
                mesh:SetVertexWeights(vertex, if right then { Hand = 1 } else { Shoulder = 1 })
            end
            local look = arm:GetComponent(Renderable)
            assert(look.HiddenBones == "")
            look.HiddenBones = " Elbow, Nobody "
            "#,
        "hidden bones",
    );
    let world = world.borrow();
    let arm = world.seen().find(|part| part.name == "Arm").unwrap().id;
    let posed = world.posed_geometry(arm).expect("a posed skin");
    assert!(!posed.is_empty());
    for vertex in posed.iter() {
        let [x, y, z] = vertex.position;
        if x > 0.0 {
            assert!(
                (x - 0.5).abs() < 1e-3 && y.abs() < 1e-3 && z.abs() < 1e-3,
                "{x} {y} {z}"
            );
        } else {
            assert!(
                (x + 2.0).abs() < 1e-3 && (y.abs() - 0.5).abs() < 1e-3,
                "{x} {y} {z}"
            );
        }
    }
    let pose = world.skin_pose(arm).expect("skin data");
    let collapsed = pose
        .skin
        .iter()
        .filter(|bone| bone.x_axis.length() < 1e-6)
        .count();
    assert_eq!(collapsed, 2, "the renderer is given the same");
}

#[test]
fn cloned_rigs_use_independent_skin_bindings() {
    let (world, host) = host();
    run_checked(
        &host,
        r#"
            local Server = game:GetService("Server")
            local rig = Instance.new("Object")
            rig.Name = "Walker"
            local function bone(name, position, size)
                local part = Object.block()
                part.Name = name
                part:GetComponent(Geometry).Size = size or Vector3.new(0.2, 0.2, 0.2)
                part.Transform = Transform.new(position)
                part:GetComponent(Collider).Sensor = true
                part:GetComponent(Renderable).Transparency = 1
                part.Parent = rig
                return part
            end
            local root = bone("RootPart", Vector3.new(0, 3, 0), Vector3.new(2, 2, 1))
            rig:AddComponent(Animator, { SkeletonRoot = root })
            local hip = bone("Hip", Vector3.new(0, 2.5, 0))
            local knee = bone("Knee", Vector3.new(0, 1.3, 0))
            local function joint(name, object0, object1)
                local motor = Instance.new("Motor6D")
                motor.Name = name
                motor.Object0 = object0
                motor.Object1 = object1
                motor.C0 = object0.Transform:Inverse() * object1.Transform
                motor.Parent = object0
            end
            joint("Hip", root, hip)
            joint("Knee", hip, knee)

            local body = Object.block()
            body.Name = "Body"
            body:GetComponent(Geometry):MakeEditable()
            body:GetComponent(Geometry):SetMesh(Mesh.box(Vector3.new(1, 2, 1)))
            body.Transform = Transform.new(0, 1, 0)
            body:GetComponent(Collider).Sensor = true
            body.Parent = rig
            joint("Body", root, body)
            local skin = body:GetComponent(Geometry):GetMesh()
            skin:BindSkin({ hip, knee })
            assert(#skin:GetSkinBones() == 2)
            local rows = table.create(skin.VertexCount, { Knee = 1 })
            skin:SetSkinWeights(0, rows)

            local rest = skin:GetPosedVertexPosition(0)
            -- Moving the bone part moves the skin; no attachment involved.
            knee.Transform = knee.Transform + Vector3.new(0, 0, 2)
            local moved = skin:GetPosedVertexPosition(0)
            assert(math.abs(moved.Z - rest.Z - 2) < 1e-3, tostring(moved))
            knee.Transform = knee.Transform - Vector3.new(0, 0, 2)

            local movement = rig:AddComponent(Movement)
            movement.HipHeight = 2
            rig.Parent = Server

            for index = 1, 2 do
                local copy = rig:Clone()
                copy.Name = "Walker" .. index
                -- The rig's frame is its pivot: on the ground below its root.
                copy:PivotTo(Transform.new(index * 10, 0, 0))
                copy.Parent = world
            end
            "#,
        "rig skin",
    );
    let world = world.borrow();
    let walkers: Vec<_> = ["Walker1", "Walker2"]
        .iter()
        .map(|name| {
            world
                .instances()
                .iter()
                .find(|node| node.name == *name)
                .unwrap()
                .id
        })
        .collect();
    assert_ne!(walkers[0], walkers[1]);
    for model in walkers {
        let body = world
            .instances()
            .find_first_child(model, "Body", false)
            .unwrap();
        assert!(world.skin_follows_parts(body));
        let pose = world
            .skin_pose(body)
            .expect("bones and no morphs skin on the GPU");
        let seen = world.seen_id(body).unwrap();
        let geometry = seen.geometry.as_ref().unwrap();
        let from_pose =
            geometry
                .deformation()
                .unwrap()
                .deform(geometry.baked(), pose.scale, &pose.skin);
        let posed = world.posed_geometry(body).unwrap();
        assert_eq!(from_pose.len(), posed.len());
        for (gpu, cpu) in from_pose.iter().zip(posed.iter()) {
            assert!(glam::Vec3::from(gpu.position).distance(cpu.position.into()) < 1e-5);
        }
    }
}

#[test]
fn ray_hits_shared_mesh_edges() {
    let (_world, host) = host();
    run_checked(
        &host,
        r#"
            local floor = Object.block()
            floor:RemoveComponent(RigidBody)
            floor:GetComponent(Geometry).Size = Vector3.new(100, 1, 100)
            floor.Position = Vector3.new(25, -10, 2)
            floor.Parent = world

            local road = Object.block()
            road.Name = "Road"
            road:RemoveComponent(RigidBody)
            road:GetComponent(Geometry):MakeEditable()
            road.Parent = world
            local mesh = Mesh.new()
            local near, far = {}, {}
            for step = 0, 20 do
                -- A gentle bank and rise, so no triangle is axis-aligned.
                near[step] = mesh:AddVertex(Vector3.new(step, step * 0.13, 0))
                far[step] = mesh:AddVertex(Vector3.new(step, step * 0.13 + 0.7, 4))
            end
            for step = 0, 19 do
                mesh:AddFace({ far[step], far[step + 1], near[step + 1], near[step] })
            end
            local origin = road.Position
            road:GetComponent(Geometry):SetMesh(mesh)
            -- The mesh is centred in its part, and the part moved to keep it
            -- where its coordinates put it: its box is the mesh's.
            assert((road.Position - (origin + Vector3.new(10, 1.65, 2))).Magnitude < 1e-4, tostring(road.Position))
            assert((road:GetComponent(Geometry).Size - Vector3.new(20, 3.3, 4)).Magnitude < 1e-4, tostring(road:GetComponent(Geometry).Size))
            road.Transform = Transform.new(road.Position) * Transform.Angles(0, 0.3, 0)

            local params = RaycastParams.new()
            local misses, total = {}, 0
            local function probe(localPoint)
                local point = road.Transform * (localPoint - Vector3.new(10, 0, 2))
                total += 1
                local hit = world:Raycast(point + Vector3.new(0, 20, 0), Vector3.new(0, -60, 0), params)
                if not hit or hit.Instance ~= road then
                    table.insert(misses, tostring(localPoint))
                end
            end
            for step = 0, 19 do
                for i = 0, 8 do
                    local t = i / 8
                    probe(Vector3.new(step + t, 0, 4 * t))
                    probe(Vector3.new(step + 1 - t, 0, 4 * t))
                    -- Both diagonals of each quad, the shared edges and the rims.
                    probe(Vector3.new(step, 0, 4 * t))
                    probe(Vector3.new(step + t, 0, 0.001))
                    probe(Vector3.new(step + t, 0, 3.999))
                end
            end
            assert(#misses == 0, #misses .. " of " .. total .. " rays fell through: " .. table.concat(misses, ", ", 1, math.min(#misses, 8)))
        "#,
        "edge rays",
    );
}

#[test]
fn builtin_removal_invalidates_handle_and_dependent_geometry() {
    let (_world, host) = host();
    run_checked(
        &host,
        r#"
        local o = Instance.new("Object")
        o.Parent = workspace
        local ok, err = pcall(function() o:AddComponent(Collider, { Source = "FromGeometry" }) end)
        assert(not ok and string.find(tostring(err), "Geometry"), tostring(err))
        -- With no Geometry and no Source, a Collider is a primitive box.
        assert(o:AddComponent(Collider).Source == "Primitive")
        o:RemoveComponent(Collider)
        local old = o:AddComponent(Renderable, { Transparency = 0.25 })
        o:RemoveComponent(Renderable)
        local fresh = o:AddComponent(Renderable)
        assert(fresh.Transparency == 0)
        local ok2, err2 = pcall(function() return old.Transparency end)
        assert(not ok2 and string.find(tostring(err2), "removed"), tostring(err2))
        local ok3 = pcall(function() old.Transparency = 1 end)
        assert(not ok3 and fresh.Transparency == 0)

        o:AddComponent(Geometry, { Shape = "Block", Size = Vector3.new(2, 2, 2) })
        o:AddComponent(Collider)
        local ok4, err4 = pcall(function() o:RemoveComponent(Geometry) end)
        assert(not ok4 and string.find(tostring(err4), "Collider"), tostring(err4))
        local c = o:GetComponent(Collider)
        c.Source = "Primitive"
        o:RemoveComponent(Geometry)
        local ok5 = pcall(function() c.Source = "FromGeometry" end)
        assert(not ok5 and c.Source == "Primitive")
        "#,
        "component handle lifetime",
    );
}

#[test]
fn scripts_unwrap_seamed_meshes_into_lightmap_channel() {
    let (_world, host) = host();
    run_checked(
        &host,
        r#"
            local part = Object.block()
            part:GetComponent(Geometry).Size = Vector3.new(2, 1, 1)
            part:GetComponent(Geometry):MakeEditable()
            part.Parent = world
            local mesh = part:GetComponent(Geometry):GetMesh()
            local texture = mesh:GetFaceUVs(0)
            assert(not mesh:HasLightmapUVs(), "no lightmap channel to start")

            assert(mesh:SetSeams(mesh:GetEdges()) == 12, "every edge a seam")
            assert(#mesh:GetSeams() == 12)
            assert(mesh:Unwrap(nil, "Lightmap", 0.02) == 6, "a chart a side")
            assert(mesh:HasLightmapUVs())
            assert(#mesh:GetUVIslands("Lightmap") == 6)
            for index, uv in mesh:GetFaceUVs(0) do
                assert(uv == texture[index], "the texture channel is left alone")
            end
            for face = 0, 5 do
                for _, uv in mesh:GetFaceUVs(face, "Lightmap") do
                    assert(uv.X >= 0.019 and uv.X <= 0.981 and uv.Y >= 0.019 and uv.Y <= 0.981, `inside the margin: {uv}`)
                end
            end

            assert(mesh:SetTexelDensity(64, nil, "Lightmap", 256) == 6)
            local density = mesh:GetTexelDensity({ 0 }, "Lightmap", 256)
            assert(density and math.abs(density - 64) < 0.01, `{density}`)

            mesh:SetFaceUVs(0, { Vector2.new(0, 0), Vector2.new(1, 0), Vector2.new(1, 1), Vector2.new(0, 1) }, "Lightmap")
            assert(mesh:GetFaceUVs(0, "Lightmap")[3] == Vector2.new(1, 1))
            assert(not pcall(function() mesh:Unwrap(nil, "Detail") end), "an unknown channel is refused")
            mesh:ClearLightmapUVs()
            assert(not mesh:HasLightmapUVs())
            "#,
        "mesh-uvs",
    );
}
