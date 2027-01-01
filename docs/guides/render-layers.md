# Render layers

`Renderable.RenderLayer` selects which depth pass an Object renders in:

| Layer | Behavior |
| --- | --- |
| `Enum.RenderLayer.Default` | Standard world pass with normal depth testing. |
| `Enum.RenderLayer.Viewmodel` | Drawn after the world using a separate depth buffer. |

Use `Viewmodel` for first-person arms and held weapons positioned relative to the camera. Viewmodel meshes occlude each other, but world geometry cannot clip or hide them. Viewmodel Objects are excluded from static batching and bypass world frustum and draw-distance culling. Because a `Viewmodel` Object placed anywhere in the map still draws over the world, reserve this layer for camera-attached geometry and keep scene geometry on `Default`.

Viewmodels cast shadows from their world positions onto both the world and themselves. Set `Renderable.CastShadow = false` on parts that should not cast shadows (such as first-person arms when a full-body shadow is already enabled). Setting a light's `RenderLayer` to `World` prevents it from illuminating viewmodels or being shadowed by them, which is useful for weapon-mounted flashlights.

Update viewmodel transforms in `Time.Render`, which runs after the camera's render transform is finalized for the frame. For imported models, wait on `Assets:Preload({ model })` before displaying them so meshes and textures are ready. Give held models only `Geometry` and `Renderable` components. Omit `Collider` and `RigidBody` so physics, raycasts, and touch queries ignore them:

```luau
local Time = game:GetService("Time")
local gun = Instance.new("Object")
gun:AddComponent(Geometry, { Size = Vector3.new(0.1, 0.12, 0.5) })
gun:AddComponent(Renderable, { RenderLayer = Enum.RenderLayer.Viewmodel })
gun.Parent = world

Time.Render:Connect(function()
    local camera = world.CurrentCamera
    gun.Transform = camera.Transform * Transform.new(0.34, -0.42, -1.10)
end)
```

Without a `Collider`, weapon raycasts pass through the held model. For multi-part models, assign `RenderLayer = Enum.RenderLayer.Viewmodel` on each part's `Renderable`.
