use crate::scripting::tests::{host, run_checked};

#[test]
fn editable_image_displays_script_drawn_pixels() {
    let (_world, host) = host();
    run_checked(
        &host,
        r#"
        local canvas = game:GetService("Assets"):CreateEditableImage({ Size = Vector2.new(64, 32) })
        assert(canvas.Size == Vector2.new(64, 32))
        assert(string.sub(canvas.ContentId, 1, 20) == "asterune://editable/")
        canvas:Clear(Color.new(0, 0, 0))
        canvas:DrawRectangle(Vector2.new(0, 0), Vector2.new(8, 8), Color.new(1, 0, 0))
        canvas:DrawCircle(Vector2.new(32, 16), 6, Color.new(0, 1, 0))
        canvas:DrawLine(Vector2.new(0, 30), Vector2.new(63, 30), Color.new(0, 0, 1), 0, 2)
        local red = canvas:ReadPixels(Vector2.new(2, 2), Vector2.new(1, 1))
        assert(buffer.readu8(red, 0) == 255 and buffer.readu8(red, 1) == 0 and buffer.readu8(red, 3) == 255)
        local green = canvas:ReadPixels(Vector2.new(32, 16), Vector2.new(1, 1))
        assert(buffer.readu8(green, 1) == 255)
        local pixels = buffer.create(4 * 4)
        buffer.fill(pixels, 0, 200)
        canvas:WritePixels(Vector2.new(60, 0), Vector2.new(2, 2), pixels)
        assert(buffer.readu8(canvas:ReadPixels(Vector2.new(61, 1), Vector2.new(1, 1)), 0) == 200)
        assert(not pcall(function() canvas:WritePixels(Vector2.new(0, 0), Vector2.new(2, 2), buffer.create(3)) end))
        assert(not pcall(function() game:GetService("Assets"):CreateEditableImage({ Size = Vector2.new(0, 10) }) end))

        local label = Instance.new("ImageLabel")
        label.Image = canvas.ContentId
        assert(label.Image == canvas.ContentId)
        "#,
        "canvas",
    );
}

#[test]
fn script_sets_texture_graph_output_with_parameters() {
    let (_world, host) = host();
    run_checked(
        &host,
        r#"
        local assets = game:GetService("Assets")
        local rock = assets:GetTextureGraphOutput("asset://TextureGraphs/Rock.texgraph", "BaseColor", {
            Tint = Color.new(1, 0.5, 0), Scale = 3, seed = 9,
        })
        assert(rock == "asset://TextureGraphs/Rock.texgraph#BaseColor?Scale=3&Tint=ff8000&seed=9", rock)
        assert(assets:GetTextureGraphOutput("asset://TextureGraphs/Rock.texgraph", "Normal") == "asset://TextureGraphs/Rock.texgraph#Normal")
        assert(not pcall(function() assets:GetTextureGraphOutput("asset://Images/rock.png", "BaseColor") end))
        local decal = Instance.new("ImageLabel")
        decal.Image = rock
        assert(decal.Image == rock)
        "#,
        "graph output",
    );
}
