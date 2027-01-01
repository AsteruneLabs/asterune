# Navigation and pathfinding

The `Navigation` service computes multi-layer 3D paths across static geometry, terrain, stairs, ledges, climbable surfaces, and custom off-mesh links. Path computation runs off the script thread against a snapshot of scene colliders, terrain, floor materials, `NavArea` modifiers, and `PathfindingLink` connections.

## Creating and computing a path

Call `Navigation:CreatePath(agentParameters?)` to build a `Path`, then run `ComputeAsync` (yielding) or `Compute` (non-blocking):

```luau
local Navigation = game:GetService("Navigation")

local path = Navigation:CreatePath({
	AgentRadius = 0.5,
	AgentHeight = 1.6,
	AgentCanJump = true,
	AgentCanClimb = true,
	Costs = {
		Mud = 4,
		Lava = math.huge,
	},
})

path:ComputeAsync(startPos, goalPos)

if path.Status == Enum.PathStatus.Success then
	for _, wp in path:GetWaypoints() do
		print(wp.Action, wp.Position, wp.Label)
	end
end
```

### Agent parameters

All fields in `agentParameters` are optional:

| Parameter | Default | Description |
| --- | --- | --- |
| `AgentRadius` | `0.5` | Agent horizontal radius in meters (minimum `0.05`). |
| `AgentHeight` | `1.4` | Required vertical clearance in meters (minimum `0.1`). |
| `AgentCanJump` | `true` | Allows upward/gap jump transitions up to `AgentJumpHeight`. |
| `AgentCanClimb` | `false` | Allows climbing `Climbable` surfaces (such as ladders and trusses). |
| `AgentStepHeight` | `0.5` | Maximum stair or curb step height in meters. |
| `AgentJumpHeight` | `1.5` | Maximum jump height in meters. |
| `AgentMaxDropHeight` | `3.0` | Maximum safe drop distance in meters. |
| `AgentMaxSlope` | `89.0` | Maximum walkable slope angle in degrees (strictly below `89.9`). |
| `WaypointSpacing` | `nil` | When set (`>= 0.5` m), subdivides straight segments at that interval; when omitted, emits corners and action transitions only. |
| `Costs` | `{}` | Map of `NavArea.Label`, `PathfindingLink.Label`, or `Enum.Material` name to traversal cost multiplier (`math.huge` marks a region impassable). |

### Non-blocking requests

Use `path:Compute(start, finish)` when you want to continue running game logic while the path computes:

```luau
local request = path:Compute(startPos, goalPos)
request.Completed:Connect(function(status)
	if status == Enum.PathStatus.Success then
		movement:Follow(path)
	end
end)
```

`PathRequest` exposes `Status` (`Enum.PathRequestStatus`: `Pending`, `Done`, `Cancelled`), `Result` (`Enum.PathStatus`), `Cancel()`, `Wait()`, and `Completed(status)`.

## Path status, waypoints, and replanning

- **`path.Status`**: `Enum.PathStatus` (`Success`, `ClosestNoPath`, `NoPath`, `FailStartNotEmpty`, or `FailFinishNotEmpty`).
- **`path:GetWaypoints()`**: Returns an array of `PathWaypoint` values, each with `Position` (`Vector3`), `Action` (`Enum.PathWaypointAction`: `Walk`, `Jump`, `Fall`, `Climb`, or `Custom`), and `Label` (`string`).
- **`path:GetCurvePoints()`**: Converts the waypoints into control points compatible with `Curve:SetCurvePoints` (see [Editor tools → Curves](editor-tools.md#curves)).
- **Occlusion and replanning**:
  - Set `path.Progress` to the 1-based index of the agent's current waypoint so occlusion checks ignore segments already passed.
  - Call `path:CheckOcclusionAsync(startIndex)` to return the 1-based index of the first blocked waypoint, or `-1` if clear.
  - Connecting `path.Blocked(waypointIndex)` or `path.Unblocked(waypointIndex)` enables automatic occlusion watching on the path.
  - Set `path.AutoReplan = true` to replan automatically when a watched path becomes blocked, or call `path:Replan(from?)` manually. `path.Replanned(status, replaced)` fires when replanning finishes.

## Authoring navigation areas and links

### `NavArea` component

Attach a `NavArea` component to any `Object` with geometry or a collider to influence pathfinding inside its bounds:

- **`Label`**: Names the region so `Costs[label]` in `CreatePath` can raise or lower its traversal cost (for example, roads at `0.5`, mud at `4`, restricted zones at `math.huge`).
- **`PassThrough`**: When `true`, agents plan through the `Object`'s collider as if it were open (useful for breakable doors or scripted gates).

Toggle **Show → Navigation areas** in Studio's viewport bar to visualize `NavArea` volumes.

### `PathfindingLink`

A `PathfindingLink` instance connects two attachment `Object`s (`Attachment0` and `Attachment1`) so agents can traverse teleporters, elevators, zip lines, or scripted gaps that are not physically walkable:

- **`Label`**: Applied to the generated `PathWaypoint.Label` (with `Action = Enum.PathWaypointAction.Custom`) and matched against `AgentParameters.Costs`.
- **`IsBidirectional`**: Defaults to `true`. Set to `false` for one-way drops or teleporters from `Attachment0` to `Attachment1`.

## Using paths with `Movement`

Objects with a `Movement` component can navigate directly without managing `Path` instances manually:

```luau
local movement = npc:GetComponent(Movement)
local goal = movement:MoveTo(world.Shop)
goal.Reached:Connect(function() print("Arrived") end)
goal.Failed:Connect(function(reason) warn("Failed:", reason) end)
```

`MoveTo` derives agent dimensions, step height, slope limit, jump height, and climb capability from the `Object`'s `Movement` and mode components. Pass a precomputed `Path` with `movement:Follow(path)` when you need custom `Costs` or link handling (see [Characters → Moving Objects with `Movement`](characters.md#moving-objects-with-movement)).

## Limits

Horizontal search range is capped at 500 meters, vertical reach per step at `±25` meters, and A* node expansions at `400,000` per query (automatically retrying with expanded search margins when corridors wind around obstacles).
