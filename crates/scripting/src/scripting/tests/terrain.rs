use crate::instance::{InstanceComponent, TerrainMaterial};
use crate::place;
use crate::scripting::tests::{host, run_checked};

#[test]
fn carving_with_air_hollows_ball() {
    let (_, host) = host();
    run_checked(
        &host,
        r#"
        local terrain = world.Terrain
        terrain:FillBall(Vector3.new(0, 0, 0), 5.6, Enum.Material.Rock)
        for _, x in {0, 1.3, 2.9, 4.1} do
            local top = math.sqrt(5.6 * 5.6 - x * x)
            local height = terrain:GetHeight(x, 0)
            assert(math.abs(height - top) < 0.08, `{height} at {x}, not {top}`)
        end

        terrain:FillCapsule(Vector3.new(-16.8, 0, 0), Vector3.new(16.8, 0, 0), 1.68, Enum.Material.Air)
        assert((terrain:Sample(Vector3.zero)) > 0, "the middle is open")
        assert((terrain:Sample(Vector3.new(0, 3.6, 0))) < 0, "the roof stands")
        "#,
        "terrain-smooth-fill",
    );
}

#[test]
fn sculpt_builds_and_reports_height() {
    let (_, host) = host();
    run_checked(
        &host,
        r#"
        local terrain = world.Terrain
        terrain:FillBlock(Transform.new(0, -8, 0), Vector3.new(128, 16, 128), Enum.Material.Grass)
        local ground = terrain:GetHeight(2, 2)
        assert(ground and math.abs(ground) < 0.5, "flat ground at 0, got " .. tostring(ground))

        local changed = terrain:Sculpt("Add", Vector3.new(0, 0, 0), 16, {
            Strength = 1, Material = Enum.Material.Rock,
        })
        assert(changed, "the brush changed nothing")
        local peak = terrain:GetHeight(2, 2)
        assert(peak > 10, "a mound rose to " .. tostring(peak))

        terrain:Sculpt("Flatten", Vector3.new(0, 0, 0), 24, {
            Strength = 1, PlanePosition = Vector3.new(0, 4, 0), PlaneNormal = Vector3.yAxis,
        })
        terrain:Sculpt("Flatten", Vector3.new(0, 0, 0), 24, {
            Strength = 1, PlanePosition = Vector3.new(0, 4, 0),
        })
        local flat = terrain:GetHeight(2, 2)
        assert(math.abs(flat - 4) < 1.5, "flattened to the plane, got " .. tostring(flat))

        local ok, message = pcall(function()
            terrain:Sculpt("Squash", Vector3.zero, 4)
        end)
        assert(not ok and string.find(tostring(message), "not an operation"), "unknown operations are refused")
        "#,
        "terrain-sculpt",
    );
}

#[test]
fn generated_ground_fills_region_and_is_copied() {
    let (_, host) = host();
    run_checked(
        &host,
        r#"
        local terrain = world.Terrain
        local region = Region3.new(Vector3.new(-32, -8, -32), Vector3.new(32, 24, 32))
        assert(terrain:Generate(region, { Seed = 7, Biomes = {"Hills"}, BiomeSize = 40 }))
        for _, at in {-31, -9, 14, 31} do
            local height = terrain:GetHeight(at, at)
            assert(height and height > -8 and height <= 24, tostring(height))
        end
        assert(terrain:GetHeight(80, 0) == nil, "nothing outside the region")

        local copy = terrain:CopyRegion(Region3.new(Vector3.new(0, -8, 0), Vector3.new(8, 24, 8)))
        terrain:PasteRegion(copy, Vector3.new(200, -8, 0), true)
        local here, there = terrain:GetHeight(4, 4), terrain:GetHeight(204, 4)
        assert(math.abs(here - there) < 0.1, `{here} became {there}`)

        terrain:SetMaterialColor(Enum.Material.Grass, Color.new(1, 0, 0))
        local color = terrain:GetMaterialColor(Enum.Material.Grass)
        assert(color.R == 1 and color.G == 0 and color.B == 0, "the colour stuck: " .. tostring(color))
        "#,
        "terrain-generate",
    );
}

#[test]
fn terrain_raycast_respects_filter() {
    let (_, host) = host();
    run_checked(
        &host,
        r#"
        local terrain = world.Terrain
        terrain:FillBlock(Transform.new(0, -8, 0), Vector3.new(128, 16, 128), Enum.Material.Sand)
        terrain:FillBlock(Transform.new(40, 0, 0), Vector3.new(32, 16, 32), Enum.Material.Rock)

        local hit = world:Raycast(Vector3.new(40, 50, 0), Vector3.new(0, -100, 0))
        assert(hit, "the ray hit nothing")
        assert(hit.Instance == terrain, "it hit " .. tostring(hit.Instance))
        assert(hit.Material == Enum.Material.Rock, "on rock, got " .. tostring(hit.Material))
        assert(math.abs(hit.Position.Y - 8) < 0.02, "at the top, got " .. tostring(hit.Position))

        local params = RaycastParams.new()
        params.FilterDescendantsInstances = {terrain}
        assert(world:Raycast(Vector3.new(40, 50, 0), Vector3.new(0, -100, 0), params) == nil,
            "a filter can leave terrain out")
        "#,
        "terrain-raycast",
    );
}

#[test]
fn terrain_jobs_commit_in_order_and_skip_cancelled_jobs() {
    let (world, host) = host();
    run_checked(
        &host,
        r#"
        local terrain = world.Terrain
        local region = Region3.new(Vector3.new(-64.0, -2.0, -64.0), Vector3.new(64.0, 0, 64.0))
        _G.fill = terrain:FillRegionAsync(region, Enum.Material.Grass)
        assert(_G.fill.Status == Enum.TerrainJobStatus.Running and _G.fill.Progress == 0)
        assert(terrain:GetHeight(0, 0) == nil, "nothing is written in the call")
        _G.done = nil
        _G.fill.Completed:Connect(function(status) _G.done = status end)
        task.spawn(function()
            local status = _G.fill:Wait()
            _G.waited = status
        end)
        "#,
        "fill",
    );
    host.finish_terrain_jobs();
    run_checked(
        &host,
        r#"
        local terrain = world.Terrain
        assert(_G.fill.Status == Enum.TerrainJobStatus.Done and _G.fill.Progress == 1)
        assert(_G.done == Enum.TerrainJobStatus.Done and _G.waited == Enum.TerrainJobStatus.Done)
        assert(terrain:GetHeight(10, 10) == 0)

        local swap = terrain:ReplaceMaterialAsync(Region3.new(Vector3.new(-64.0, -2.0, -64.0), Vector3.new(0, 0, 64.0)),
            Enum.Material.Grass, Enum.Material.Sand)
        local clear = terrain:ClearRegionAsync(Region3.new(Vector3.new(32.0, -2.0, -64.0), Vector3.new(64.0, 0, 64.0)))
        local generate = terrain:GenerateAsync(Region3.new(Vector3.new(280, -16.0, 280), Vector3.new(282.0, 16.0, 282.0)), { Seed = 3 })
        local cancelled = terrain:FillRegionAsync(Region3.new(Vector3.new(560, 0, 0), Vector3.new(672, 2.0, 112)), Enum.Material.Rock)
        cancelled:Cancel()
        assert(cancelled.Status == Enum.TerrainJobStatus.Cancelled)
        _G.jobs = { swap, clear, generate }

        terrain:SetMaterialVariant(Enum.Material.Grass, "Moss")
        assert(terrain:GetMaterialVariant(Enum.Material.Grass) == "Moss")
        assert(terrain:GetMaterialVariant(Enum.Material.Sand) == nil)
        "#,
        "more",
    );
    host.finish_terrain_jobs();
    run_checked(
        &host,
        r#"
        local terrain = world.Terrain
        for _, job in _G.jobs do
            assert(job.Status == Enum.TerrainJobStatus.Done, tostring(job))
        end
        local function top(x, z)
            return (select(3, terrain:Sample(Vector3.new(x, 0, z))))
        end
        assert(top(-10, 10) == Enum.Material.Sand)
        assert(top(10, 10) == Enum.Material.Grass)
        assert(terrain:GetHeight(40, 10) == nil, "cleared")
        assert(terrain:GetHeight(600, 50) == nil, "the cancelled job wrote nothing")
        assert(terrain:GetHeight(281, 281), "generation landed")
        "#,
        "after",
    );
    let saved = place::save_place(world.borrow().instances()).unwrap();
    let loaded = place::load_place(&saved).unwrap();
    let terrain = loaded
        .iter()
        .find_map(|node| match &node.component {
            InstanceComponent::Terrain(terrain) => Some(terrain.clone()),
            _ => None,
        })
        .unwrap();
    assert_eq!(
        terrain.field.palette().variant(TerrainMaterial::GRASS),
        Some("Moss")
    );
}

#[test]
fn terrain_layers_and_rules_round_trip() {
    let (_world, host) = host();
    run_checked(
        &host,
        r#"
        local terrain = world.Terrain
        terrain:SetLayer("River bed", {
            Material = Enum.Material.Gravel,
            Color = Color.new(0.5, 0.25, 0.125),
            Ruggedness = 0.25,
        })
        terrain:FillBlock(Transform.new(0, -2, 0), Vector3.new(16, 4, 16), "River bed")
        assert(select(3, terrain:Sample(Vector3.new(1, 0, 1))) == Enum.Material.Gravel)

        terrain:SetMaterialRules({
            { Material = "River bed", Flow = NumberRange.new(0.4, 1) },
            { Material = Enum.Material.Rock, Over = { Enum.Material.Grass }, Slope = NumberRange.new(35, 90), Softness = 0.1 },
        })
        local rules = terrain:GetMaterialRules()
        assert(#rules == 2)
        assert(rules[1].Material == "River bed")
        assert(rules[1].Slope == nil)
        assert(math.abs(rules[1].Flow.Min - 0.4) < 1e-5 and rules[1].Flow.Max == 1)
        assert(rules[2].Material == Enum.Material.Rock)
        assert(rules[2].Over[1] == Enum.Material.Grass)
        assert(rules[2].Slope.Min == 35 and rules[2].Slope.Max == 90)

        assert(terrain:GetLayers()["River bed"].Material == Enum.Material.Gravel)
        assert(terrain:GetMaterialRuggedness("River bed") == 0.25)
        assert(terrain:GetMaterialRuggedness(Enum.Material.Grass) == 0)
        terrain:SetMaterialRuggedness(Enum.Material.Grass, 40)
        assert(terrain:GetMaterialRuggedness(Enum.Material.Grass) == 3)
        terrain:SetMaterialRuggedness(Enum.Material.Grass, nil)
        assert(terrain:GetMaterialRuggedness(Enum.Material.Grass) == 0)
        assert(not pcall(function()
            terrain:FillBall(Vector3.zero, 2, "No such layer")
        end))
        terrain:RemoveLayer("River bed")
        assert(terrain:GetLayers()["River bed"] == nil)
        "#,
        "layers",
    );
}

#[test]
fn traced_water_follows_valley_and_fills_pit() {
    let (_, host) = host();
    run_checked(
        &host,
        r#"
        local terrain = world.Terrain
        local rows = {}
        for z = -100, 100 do
            local row = {}
            for x = -100, 100 do
                local pit = math.sqrt((x + 40) ^ 2 + (z - 70) ^ 2) < 12
                table.insert(row, 30 - x * 0.05 + math.abs(z) * 0.2 - (if pit then 20 else 0))
            end
            table.insert(rows, row)
        end
        terrain:WriteHeights(-100, -100, rows, Enum.Material.Grass)
        local region = Region3.new(Vector3.new(-100, 0, -100), Vector3.new(100, 0, 100))
        local found = terrain:TraceWater(region, { LeastLand = 8000 })
        local river = found.Rivers[1]
        assert(#river.Points >= 2 and #river.Points == #river.Widths)
        for _, point in river.Points do
            assert(math.abs(point.Z) < 6, tostring(point))
        end
        assert(river.Points[#river.Points].X > 90)
        assert(#found.Lakes == 1)
        local lake = found.Lakes[1].Position
        assert((Vector2.new(lake.X, lake.Z) - Vector2.new(-40, 70)).Magnitude < 12, tostring(lake))
        assert(#terrain:TraceWater(region, { Rivers = 0 }).Rivers == 0)
        "#,
        "terrain-trace-water",
    );
}

#[test]
fn terrain_rejects_air_where_ground_stays() {
    let (_, host) = host();
    run_checked(
        &host,
        r#"
        local terrain = world.Terrain
        local Air, Sand = Enum.Material.Air, Enum.Material.Sand
        local region = Region3.new(Vector3.new(-8, -4, -8), Vector3.new(8, 0, 8))
        terrain:FillRegion(region, Sand)
        for name, call in {
            ReplaceMaterial = function() terrain:ReplaceMaterial(region, Sand, Air) end,
            ReplaceMaterialAsync = function() terrain:ReplaceMaterialAsync(region, Sand, Air) end,
            WriteHeights = function() terrain:WriteHeights(0, 0, {{1, 1}, {1, 1}}, Air) end,
            Sculpt = function() terrain:Sculpt("Paint", Vector3.zero, 4, { Material = Air }) end,
            SetMaterialRules = function() terrain:SetMaterialRules({{ Material = Air }}) end,
        } do
            assert(not pcall(call), `{name} took Air`)
        end
        assert(select(3, terrain:Sample(Vector3.new(0, -0.1, 0))) == Sand)
        "#,
        "terrain-air",
    );
}

#[test]
fn landscape_edits_reject_regions_too_wide_or_far() {
    let (_, host) = host();
    run_checked(
        &host,
        r#"
        local terrain = world.Terrain
        local function box(x, z, wide, deep)
            return Region3.new(Vector3.new(x, 0, z), Vector3.new(x + wide, 16, z + deep))
        end
        for name, call in {
            strip = function() terrain:Generate(box(0, 0, 100000, 4)) end,
            far = function() terrain:Generate(box(2e9, 0, 64, 64)) end,
            heights = function() terrain:WriteHeights(2147483647, 0, {{1, 1}, {1, 1}}, Enum.Material.Sand) end,
            image = function() terrain:ImportHeightmap(box(0, 0, 1e6, 1e6), "none.png") end,
            copy = function() terrain:CopyRegion(box(2e9, 0, 8, 8)) end,
            read = function() terrain:ReadHeights(box(2e9, 0, 8, 8)) end,
        } do
            local ok, message = pcall(call)
            assert(not ok and string.find(tostring(message), "000,000 m") or string.find(tostring(message), "4,096 m"),
                `{name}: {message}`)
        end
        assert(terrain:GetHeight(0, 0) == nil)
        "#,
        "terrain-reach",
    );
}

#[test]
fn terrain_keeps_open_ended_rules_when_saved() {
    let (world, host) = host();
    run_checked(
        &host,
        r#"
        local terrain = world.Terrain
        terrain:FillBlock(Transform.new(0, -2, 0), Vector3.new(16, 4, 16), Enum.Material.Rock)
        terrain:SetMaterialRules({
            { Material = Enum.Material.Snow, Height = NumberRange.new(90, math.huge) },
            { Material = Enum.Material.Sand, Height = NumberRange.new(0 / 0, 2) },
        })
        "#,
        "terrain-open-rules",
    );
    let saved = {
        let world = world.borrow();
        world.terrain().unwrap().to_record()
    };
    let read = crate::instance::TerrainComponent::from_record(&saved).unwrap();
    assert_eq!(read.field.palette().rules.len(), 2);
    assert!(read.field.bounds().is_some());
    assert_eq!(read, *world.borrow().terrain().unwrap());
}

static LATE: std::sync::Mutex<Option<Vec<u8>>> = std::sync::Mutex::new(None);

inventory::submit! {
    crate::assets::ImageGenerator {
        kind: crate::assets::AssetKind::VolumeTexture,
        generate: |_, _, _| {
            let made = LATE.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            made.clone().ok_or(crate::assets::AssetError::StillMaking)
        },
    }
}

#[test]
fn heightmap_import_waits_for_pending_image() {
    let root = asterune_testkit::scratch_path("late-heightmap");
    std::fs::create_dir_all(root.join("volumes")).unwrap();
    std::fs::write(root.join("volumes/Late.ktx2"), b"volume").unwrap();
    crate::assets::set_project_root(Some(root));
    let (_, host) = host();
    run_checked(
        &host,
        r#"
        local terrain = world.Terrain
        local region = Region3.new(Vector3.new(0, 0, 0), Vector3.new(32, 8, 32))
        task.spawn(function()
            _G.changed = terrain:ImportHeightmap(region, "asset://volumes/Late.ktx2")
        end)
        local called, message = pcall(function()
            local compare = function() return terrain:ImportHeightmap(region, "asset://volumes/Late.ktx2") end
            table.sort({ 1, 2 }, compare)
        end)
        assert(not called and string.find(tostring(message), "still being made"), tostring(message))
        "#,
        "late-heightmap",
    );
    for _ in 0..10 {
        host.step(1.0 / 60.0);
    }
    run_checked(&host, "assert(_G.changed == nil)", "late-heightmap-waits");

    let mut made = std::io::Cursor::new(Vec::new());
    image::GrayImage::from_pixel(8, 8, image::Luma([255]))
        .write_to(&mut made, image::ImageFormat::Png)
        .unwrap();
    *LATE.lock().unwrap() = Some(made.into_inner());
    crate::assets::note_made();
    for _ in 0..10 {
        host.step(1.0 / 60.0);
    }
    run_checked(
        &host,
        r#"
        assert(_G.changed == true)
        local height = world.Terrain:GetHeight(16, 16)
        assert(height and math.abs(height - 8) < 0.1, tostring(height))
        "#,
        "late-heightmap-made",
    );
    crate::assets::set_project_root(None);
}
