# Your first game

This tutorial builds a small game where players walk around collecting coins while a counter tracks their score. It requires two short scripts and assumes [Asterune is installed](install.md); no prior Astra experience is needed.

## Create the project

In Studio, select **New Project** on the Home window, choose the **Baseplate** template with **Astra** as the language, and name the project `Coins`.

To create it from the terminal instead:

```sh
asterune new coins --astra
cd coins
```

The Baseplate template includes a ground plane, a spawn point, and a follow camera. The `@asterune/character` package provides default player movement and jumping.

Press **F5** in Studio or run `asterune run` to playtest. Move with **W**, **A**, **S**, and **D**, and jump with **Space**.

## Spawn and collect coins

Scripts in `Server` execute on the server, which owns authoritative game state. Create a script named `Coins`:

- **In Studio:** Select **Server** in the Explorer, press **Ctrl+Shift+I**, and insert a **Script**.
- **In a text editor:** Create `Server/Coins.script.astra`.

```luau
--!strict
local Players = game:GetService("Players")
local World = game:GetService("World")

local SPOTS = {
	Vector3.new(0, 1, -8),
	Vector3.new(6, 1, -12),
	Vector3.new(-6, 1, -12),
	Vector3.new(0, 1, -16),
}

local function addCoin(position: Vector3)
	local coin = Object.ball {
		Name = "Coin",
		Parent = World,
		Position = position,
		Size = Vector3.new(1, 1, 1),
		Color = Color.fromRGB(255, 196, 64),
		Physics = "Static",
		Collider { Sensor = true },
		Trigger,
	}
	coin:GetComponent(Trigger).Entered:Connect(function(object)
		local player = Players:GetPlayerFromBody(object)
		if not player then
			return
		end
		local coins = player:GetAttribute("Coins")
		player:SetAttribute("Coins", (if typeof(coins) == "number" then coins else 0) + 1)
		coin:Destroy()
	end)
end

for _, position in SPOTS do
	addCoin(position)
end
```

Run the game again. Four gold spheres appear in front of the spawn point and disappear when touched.

### How it works

- `Object.ball` is a [recipe](../guides/composition.md#recipes) that creates an `Object` preconfigured with geometry, rendering, and collision components.
- `Physics = "Static"` prevents gravity from pulling the coin down.
- `Collider { Sensor = true }` allows players to pass through the coin without physical collision, while `Trigger` emits `Entered` when another collider overlaps it.
- `Entered` fires for any moving object, so `Players:GetPlayerFromBody` filters for player characters.
- Storing the coin count as an attribute on the `Player` replicates the value to the client automatically.

## Display the score

UI is local to each client. Create a script named `Score` in `Client` (`Client/Score.script.astra`):

```luau
--!strict
local Players = game:GetService("Players")
local player = Players.LocalPlayer

local label = Instance.new("TextLabel", {
	AnchorPoint = Vector2.new(0.5, 0),
	Position = UDim2.new(0.5, 0, 0, 24),
	AutomaticSize = Enum.AutomaticSize.XY,
	BackgroundTransparency = 1,
	TextColor = Color.new(1, 1, 1),
	TextSize = 32,
})
Instance.new("ScreenGui", { Name = "Score", Parent = player.UI, label })

local function show()
	local coins = player:GetAttribute("Coins")
	label.Text = `Coins: {if typeof(coins) == "number" then coins else 0}`
end

player:GetAttributeChangedSignal("Coins"):Connect(show)
show()
```

Run the game and collect a coin. The counter at the top of the screen increments as each coin is picked up.

`UDim2` takes a relative scale and a pixel offset for each axis (here, 50% across the viewport width and 24 pixels down from the top). See [Building interfaces](../guides/ui.md) for layouts, styling, and interactive controls.

## Check the project

Run `asterune check` to type-check scripts and validate project files:

```sh
asterune check
```

Studio reports the same diagnostics live in the **Problems** panel. Runtime errors appear in the **Output** panel with the script path and line number.

## Export a build

In Studio, open **File → Export**, select your target platforms, and export. Exported builds run standalone without Studio. See [Exporting](../guides/export.md) for web builds, dedicated servers, and code signing.

## Next steps

- Spin the coins each frame with [`Time.Update`](../guides/gameplay-services.md) or play a [sound](../guides/audio.md) on pickup.
- Build a level using the [editor tools](../guides/editor-tools.md) and [terrain](../guides/terrain.md).
- Turn the coin into a [custom component](../guides/components.md) or a reusable scene so you can place copies visually.
- Read [Core concepts](core-concepts.md) for an overview of the engine's architecture.
