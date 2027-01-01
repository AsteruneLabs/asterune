# Multiplayer

`asterune-server` hosts an authoritative game session over UDP, and over WebTransport or WebSockets for [players in a browser](#players-in-a-browser). Standalone clients connect directly with `--connect <host:port>`. No account or hosted backend is required.

## Running an exported server

[Export a client and dedicated server](export.md#dedicated-servers) from the same project. On the server host:

```sh
./MyGame --profile lobby --listen 0.0.0.0:27015 --max-players 16
```

On the client machine:

```sh
./MyGame --connect play.example.com:27015
```

The server address must be reachable over UDP. Exported binaries locate their bundled game alongside the executable regardless of the current working directory. Pass `--game <file.astg>` (also accepts `.astx` or `.astra` scene files) to load another game, `--place <key>` to start on a specific scene, `--list-profiles` to inspect available server profiles, and `--help` to list all operator flags.

## Players in a browser

A [web export](export.md#web) connects to the same dedicated servers over WebTransport or WebSockets. Browser transport uses a separate listener port, disabled until explicitly configured:

```sh
./MyGame --listen 0.0.0.0:27015 --web 0.0.0.0:27016 \
  --web-certificate fullchain.pem --web-key privkey.pem
```

Point the web client at that port via the canvas attributes:
`data-arguments='["--connect", "play.example.com:27016"]'`. The address can be `host:port`, or a full `ws://` / `wss://` URL when served behind a proxy on a path.

When using TLS directly on the server, open the web port for both UDP and TCP:
- The browser attempts **WebTransport** (UDP) first, avoiding head-of-line blocking on packet loss as on desktop clients.
- If UDP is blocked or the browser lacks WebTransport support, it falls back to **WebSockets** (TCP), where packet loss stalls subsequent packets and increases stutter on poor links.

Pages served over HTTPS require encrypted connections and a valid PEM certificate. The server automatically reloads renewed certificates without disconnecting active players. Alternatively, terminate TLS at a reverse proxy forwarding to a plain `--web 127.0.0.1:27016` listener and pass `--web-proxy 127.0.0.1` (comma-separated for multiple proxies) so the server reads client IPs from `X-Forwarded-For`; without `--web-proxy`, all browser clients share one IP for join rate limits. Clients behind a reverse proxy always use WebSockets. Localhost testing requires neither TLS nor a proxy.

Browser clients cache up to 512 MB of server-streamed meshes across visits. Clients launched without `--player` receive a persistent browser-generated name.

## Hosting or joining from a running game

A desktop client can host a listen server in-process with `--host <port>` (use `0` to bind any free port). Other players connect with `--connect <host>:<port>`:

```sh
./MyGame --host 27015
```

Game scripts can start or join sessions at runtime (for example, from a lobby menu):

```luau
local Network = game:GetService("Network")
Network:Host(27015)                 -- or Network:Host() for any free port
Network:Join("192.168.1.20:27015")
```

Calling `Host` or `Join` ends the active session and transitions the same window into the new session. The world and scripts restart fresh; pass state across sessions through the server or persisted save data.

On a listen server, `Network.Mode` is `"ListenServer"` and `Network.Port` is the bound port. If starting the new session fails (such as when the port is already in use), the player remains in the current session and the error is logged. Calls are rejected in the following cases:
- Inside Studio, on a dedicated server, or in an offline-only build.
- Calling `Host` in an `online-client` build (which omits server code) or in a web export.
- Calling `Join` with an address that is not formatted as `host:port`.

Listen servers bind on all interfaces; allow inbound UDP on the chosen port through the host firewall and router for external players.

## Server profiles and operator settings

A game's `asterune.server.json` declares its server profiles:

```json
{
  "formatVersion": 1,
  "profiles": {
    "lobby": {"places": ["lobby"], "maxPlayers": 32},
    "match": {
      "placeTags": ["map"],
      "maxPlayers": 8,
      "lifecycle": "session",
      "joinPolicy": "reserved",
      "idleShutdownSeconds": 45
    }
  }
}
```

Scene keys and tags correspond to [games and scenes](games-and-places.md) and are validated by `asterune doctor <project>` before export.

> [!NOTE]
> The standalone server starts with an open join authority. Declaring `"joinPolicy": "reserved"` in a profile does not enforce access control on its own (startup logs a warning); pair it with a custom [`TokenAuthority`](#player-identity) or admission plugin.

Operator settings resolve in order of precedence: CLI flags, `ASTERUNE_SERVER_*` environment variables, `server.config.json` beside the executable (or `--config <file>`), and export defaults. For example, `ASTERUNE_SERVER_MAX_PLAYERS=8` maps to `--max-players 8`. Pass `--profile <name>` to select a profile; otherwise the built-in `default` profile is used (override `default` in `asterune.server.json` to change the fallback).

## Monitoring and shutdown

Pass `--status 127.0.0.1:8080` to enable the optional HTTP status listener (off by default):

```sh
curl http://127.0.0.1:8080/health
curl http://127.0.0.1:8080/ready
curl http://127.0.0.1:8080/metrics
```

`/metrics` returns JSON telemetry including total tick cost, per-phase timings (`phaseNs`), and per-system timings (`systemNs`, `systemMaxNs`, keyed by system label) to pinpoint slow ticks. Bind the status listener only to an operator-accessible interface; it is separate from the UDP game socket.

Pass `--log-json` for structured JSON logs. Receiving `Ctrl+C`, `SIGTERM`, or `POST /admin/stop` stops accepting new joins, marks `/ready` false, and drains the session with up to 20 seconds for graceful shutdown. Profiles configured with `idleShutdownSeconds` exit automatically after remaining empty for that duration. Process exit codes are `0` for orderly shutdown, `1` for startup failure, and `2` for a failed running session.

## Operating a running server

Configure both an admin token and `--status` to expose `/admin/...` endpoints on the status listener:

```sh
ASTERUNE_SERVER_ADMIN_TOKEN=change-me ./MyGame --status 127.0.0.1:8080
curl -H "Authorization: Bearer change-me" http://127.0.0.1:8080/admin/players
```

Without an admin token, `/admin/...` routes return `404`; requests with a missing or invalid `Authorization` header return `401`. Set `ASTERUNE_SERVER_ADMIN_TOKEN` or `adminToken` in `server.config.json` because `--admin-token` is visible in process listings. Admin endpoints use plain HTTP; keep the status listener on a private interface or behind a TLS proxy.

| Endpoint | Request body | Behavior |
| --- | --- | --- |
| `GET /admin/info` | — | Returns game, scene, job ID, player count and limit, uptime, tick, replication rate, and current simulation settings |
| `GET /admin/players` | — | Lists player and connection IDs, name, address, IP, ping, packet loss, byte counts, controlled `Object`, and position |
| `POST /admin/commands/<name>` | Game or plugin JSON | Invokes a [custom admin command](#custom-admin-commands) |
| `POST /admin/announce` | `{"text": "..."}` | Sends a server notice to all players |
| `POST /admin/players/<id>/message` | `{"text": "..."}` | Sends a server notice to one player |
| `POST /admin/players/<id>/kick` | `{"reason": "..."}` | Disconnects the player and triggers normal leave events |
| `POST /admin/players/<id>/teleport` | `{"position": [x, y, z]}` | Moves the player's controlled `Object` (character feet position) |
| `POST /admin/joinable` | `{"joinable": false}` | Disables or re-enables accepting new players |
| `POST /admin/max-players` | `{"maxPlayers": 24}` | Updates the player cap without disconnecting active players |
| `PUT /admin/simulation` | [Simulation object](#simulation-and-motion) | Replaces simulation settings for the active scene (omitted fields reset to defaults) |
| `POST /admin/stop` | — | Drains and stops the server |

Kicking a player closes their active connection; they can reconnect immediately unless blocked by a [plugin](#plugins) or join authority. Refused clients receive an error code and message (such as `server_full`, `not_joinable`, `name_in_use`, or custom plugin codes).

All admin operations are also exposed in Rust via `Server::control()`, returning a cloneable, thread-safe `ServerControl` whose methods return a `Reply` (awaitable or retrievable on the server poll thread).

### Admin access and tuning

These operator settings follow the standard CLI, environment, and config precedence (`simulation` and `rateLimits` are config-file only):

| Config field | CLI flag | Description |
| --- | --- | --- |
| `adminToken` | `--admin-token` | Enables `/admin/...` endpoints |
| `replicationRate` | `--replication-rate` | Replication passes per second (`1`–`60`), overriding `ReplicationRate` |
| `simulation` | — | Initial [physics and motion settings](#simulation-and-motion) per scene |
| `rateLimits` | — | Per-client message rate budgets by category |

`rateLimits` configures budgets for `remote`, `physics`, `control`, and `record`, each accepting `{"perSecond": n, "burst": n}`. Omitted categories use defaults. Excess messages are dropped and counted in `/metrics` under `recordsRateLimited` and `commandsRateLimited`. Each blob request consumes one `record` token; if a blob transfer stalls for 5 seconds, the client retries up to 5 times before timing out.

### Server scripts

Register a join filter in a server `Script` at startup before yielding. The example below closes tournament registration once 8 players join while allowing returning participants back in:

```luau
local players = game:GetService("Players")
local roster = {}
local registrationOpen = true

players:SetJoinFilter(function(attempt)
    if not registrationOpen and not roster[attempt.UserId] then
        return false, "Registration has closed"
    end
    return true
end)

players.PlayerAdded:Connect(function(player)
    roster[player.UserId] = true
    if #players:GetPlayers() >= 8 then
        registrationOpen = false
    end
end)
```

This roster is scoped to the current scene. For production tournaments, pair join filtering with [verified player identities](#player-identity).

- `SetJoinFilter` runs after Rust admission plugins and before adding or replacing a player. `attempt` provides `UserId`, `Name`, `Address`, `IPAddress`, and `JoinPayload` (treat `JoinPayload` as untrusted). Refusals return `join_refused` and the optional reason string to the client.
- `attempt.PlayerCount` reports active connections before admission; `attempt.MaxPlayers` reflects the current limit (including runtime operator changes). `attempt.IsReconnect` is true if the same `UserId` already has an active connection; refusing a reconnect leaves the existing connection untouched. Only servers with verified identities see reconnects: an [open server](#player-identity) refuses them first.
- Pass `nil` to remove the filter. The callback must not yield, and any error refuses the join. Cache rules loaded from external storage in memory before checking them in the filter.

### Player chat

The engine and dedicated server do not include built-in multiplayer chat packets or settings. Instead, player chat is provided by the `@asterune/chat` package (`asterune package add @asterune/chat`), implemented on standard remotes. Its server module creates `Shared.Chat` containing:

| Instance | Type | Description |
| --- | --- | --- |
| `Submitted(message)` | `BindableEvent` | Fired locally on the client by `@asterune/hud` when the player submits chat text |
| `Chatted(player, message)` | `BindableEvent` | Fired on each peer for every chat line received |
| `System(message)` | `BindableEvent` | System notice: fire on a client for a local message, or on the server to broadcast to all clients |
| `Filter(player, message)` | `BindableFunction` | Server-side filter callback (`OnInvoke`) evaluated on every incoming message |
| `Say(message)` | `RemoteEvent` | Client-to-server chat submission |
| `Line(userId, message)` | `RemoteEvent` | Server-to-client chat broadcast |
| `Notice(message)` | `RemoteEvent` | Server-to-client `System` notice |

- Server behavior: Reads `Say` using the authenticated sender from `OnServerEvent`, trims whitespace, strips control characters, truncates to 200 characters, and enforces a rate limit of 1 message per second after a burst of 5 (notifying the sender to slow down when exceeded). After `Filter` approves or modifies the line, the server fires `Chatted` and broadcasts `Line` to all clients.
- Client behavior: Forwards `Submitted` to the server. On receiving `Line`, fires `Chatted` and displays a speech bubble above the speaker (`Chat:Chat(body, message, Enum.BubbleColor.White)`). On receiving `Notice`, fires `System`.
- Offline play: Both halves run in the same `World`; messages fire once and still pass through `Filter`.

`@asterune/hud` renders the chat window offline and in multiplayer whenever `Shared.Chat` exposes `Submitted` and `Chatted`, displaying `Chatted` entries under the speaker's name and `System` messages in a muted style. Without a chat relay installed, offline messages fall back to engine chat (`Players:Chat`, `player.Chatted`).

Subscribe to relayed chat in server or client scripts:

```luau
local chat = game:GetService("Shared"):WaitForChild("Chat")
chat.Chatted.Event:Connect(function(player, message)
	print(player.Name, "said", message)
end)
```

To moderate or transform messages on the server, assign `Filter.OnInvoke`. Return the approved string, or `nil` (plus an optional reason message for the sender) to block it. `Filter.OnInvoke` may yield (for example, to call a moderation API), timing out and dropping the message after 10 seconds. Errors also drop the message and log the failure:

```luau
local chat = game:GetService("Shared"):WaitForChild("Chat")
chat.Filter.OnInvoke = function(player, message)
	if string.find(message, "https?://") then
		return nil, "Links aren't allowed here."
	end
	return (string.gsub(message, "darn", "****"))
end

chat.System:Fire("Round two starts in 10 seconds.")
```

`player.Chatted` does not fire for relayed messages. For custom routing (such as team or proximity chat), copy and modify `Server/Chat` locally. You can also supply a completely custom relay by creating `Shared.Chat` with `Submitted`, `Chatted`, and optionally `System`; `@asterune/hud` works with any relay matching that interface. Rust games interact with `BindableEvent` and `BindableFunction` via `WorldEdit::fire_bindable`, `Events<BindableFired>`, and `WorldEdit::invoke_bindable` (see [Rust games](rust-games.md#networking-and-services)).

### Game-defined messages

Games define their own message schemas, permissions, recipients, rate limits, and UI. To render multiplayer dialogue bubbles, send a game `RemoteEvent` and invoke `Chat:Chat` on receiving clients; server-side bubbles do not replicate automatically. Always derive the sender from `OnServerEvent`, validate any preset message or rate limit on the server, and enforce team or mute checks before calling `FireClient`.

Example client handler:

```luau
local messages = game:GetService("Shared"):WaitForChild("QuickMessage")
messages.OnClientEvent:Connect(function(senderId, phrase)
    local sender = game.Players:GetPlayerByUserId(senderId)
    if sender then print(sender.Name, phrase) end
end)

local function askForHelp(teammate)
    messages:FireServer(teammate.UserId, "Help")
end
```

### Server notices

`player:SendNotice(text)` queues a private notice for a player's connection. It trims whitespace, strips control characters other than newlines, and truncates to 500 characters. It returns `false` if the text is empty, the connection is closed, or the pending queue is full (1,024 notices between flushes). Iterate over `Players:GetPlayers()` to notify multiple players.

### Connection information

Server scripts can read `attempt.IPAddress` in a join filter and `player:GetIPAddress()` between `PlayerAdded` and `PlayerRemoving`. Both return a string without a port, or `nil` for transports without an IP (such as loopback). IP addresses are server-only. Do not expose them in replicated attributes, chat, or refusal reasons, and remember that multiple players may share one public IP.

`player:GetConnectionInfo()` returns a server-only table containing `ConnectionId`, `ConnectedSeconds`, the raw transport `Address`, and normalized `IPAddress` (or `nil` outside an active connection). For latency, jitter, packet loss, and byte counters, match `PlayerId` in `Network:GetConnections()` against `player.UserId`.

In Rust, `JoinAttempt`, `PlayerEntry`, and `PlayerInfo` expose `ip: Option<IpAddr>` and the original transport `address`. IPv4-mapped IPv6 addresses normalize to IPv4. `GET /admin/players` exposes the same `ip` and `address` fields. Every accepted connection receives a unique `connectionId` (`connection_id` in Rust) so plugins can distinguish reconnects from prior sessions.

### Plugins

Implement `ServerPlugin` in a custom Rust server binary and pass plugins in execution order to `asterune::server::run_with_plugins(install, plugins)`.

| Hook | Behavior |
| --- | --- |
| `admit` | Inspects each join or reconnect before the game admits the player. The first returned `Refusal` sets the client's error code and message. |
| `joined` and `left` | Runs when a player enters or disconnects; can send notices via `server.message`, update rosters, or log sessions. |
| `admin_command` | Handles a custom operator command or delegates to the next plugin. |
| `tick` | Runs roughly 10 times per second to apply state synced from background workers. |

Use `PluginContext::player_count()`, `max_players()`, and `is_joinable()` to inspect capacity and join state, and `players()` to list admitted players. Pending joins reserve a slot without firing `joined` or `left`.

To implement bans, store ban records externally, kick active matching connections, and reject banned accounts in `admit`. Never block the server thread on I/O. Update an in-memory snapshot from a background worker and issue runtime actions through `ServerControl`.

### Custom admin commands

Plugins handle authenticated JSON commands through `admin_command`:

```sh
curl -H "Authorization: Bearer $ASTERUNE_SERVER_ADMIN_TOKEN" \
  -H 'Content-Type: application/json' -d '{"playerId":42}' \
  http://127.0.0.1:8080/admin/commands/clear-delay
```

The same command can be invoked from Rust via `ServerControl::command(name, args)`. Plugins run in registration order and return `None` to pass through, `Some(Ok(value))` for a JSON response, or `Some(Err(message))` for HTTP `400`. If no plugin handles the command, the dedicated server forwards the JSON body to the active scene's Astra handler; unhandled commands return `404`.

Register a custom admin command from a server `Script` without building a custom binary:

```luau
local players = game:GetService("Players")
players:SetAdminCommand("notify", function(args)
    if type(args) ~= "table" or type(args.id) ~= "number" or type(args.text) ~= "string" then
        return nil, "Expected id and text"
    end
    local player = players:GetPlayerByUserId(args.id)
    if not player or not player:SendNotice(args.text) then
        return nil, "Could not queue the notice"
    end
    return { queued = true }
end)
```

POST `{"id":42,"text":"Your match is ready"}` to `/admin/commands/notify`. Command names use ASCII letters, digits, hyphens, and underscores. Re-registering replaces the previous handler; passing `nil` unregisters it. Return a JSON-serializable value, or `nil, reason` to reject with `400`. JSON `null` values arrive as `json.null`. Handlers run synchronously and cannot yield; unhandled script errors are logged server-side and return a generic error to the caller.

### Player identity

With open joins, player IDs are derived from the client-supplied name, meaning players can change names to evade name-based restrictions or use the name of someone who is not connected. A name in use is refused with `name_in_use`, so nobody can push out a connected player; someone whose connection dropped can rejoin once the server times it out. For verified account identities, implement `TokenAuthority` and pass `ServerHooks { join: JoinPolicy::Token(authority), plugins }` to `asterune::server::run_with_hooks(install, hooks)`. `TokenAuthority` returns an `Admission` containing the verified account ID and username exposed to plugins and game scripts. Clients authenticate with `ConnectionAuth::Token` (the standalone player's `--connect` flag uses open joins).

## Authored networking settings

Project networking settings live in `settings.json` under `Network` (player cap under `Players`); see [Project settings](games-and-places.md#project-settings). Join-in-progress and bandwidth budget can be updated at runtime, while the remaining settings are read at server startup. Operator and profile player limits override the authored default. `ReplicationRate` controls outgoing replication passes per second while physics stays at its fixed tick rate. A bandwidth budget of `0` disables capping.

The `Network` service exposes connection state, transport info, timing, and traffic statistics. `RemoteEvent` supports configurable delivery mode, channel, priority, and rate limits; `RemoteFunction` always uses reliable ordered delivery. Assign network ownership from the server and validate client-authored motion according to game rules.

World streaming controls replication relevance around clients (it does not unload or reload general scene instances); call `Replication:SetAlwaysRelevant` for objects that must always replicate.

### Remote event delivery

`RemoteEvent.DeliveryMode` and `Channel` apply bidirectionally and take effect even if changed after join:
- `ReliableOrdered`: guaranteed in-order delivery.
- `Unreliable`: best-effort independent packets.
- `UnreliableSequenced`: drops packets older than the latest received on the same channel. Assign independent sequenced streams to separate channels.

Keep unreliable payloads (including envelope overhead) within the transport packet size limit. Shared string tables scope per event so a dropped packet never corrupts decoding of later events. Custom Rust clients can use `RemoteInvocation::event` and `event_arguments()`. Always pair matching client and server builds.

## Simulation and motion

By default, the server simulates shared loose rigid bodies so multiple players can push the same object while their own character movement stays locally predicted.

Default `simulation` block in `server.config.json` (any field may be omitted; rates are integer Hz):

```json
{
  "simulation": {
    "physicsAuthority": "Server",
    "solverIterations": 8,
    "maxCcdSubsteps": 4,
    "playerCollisions": true,
    "playerPushes": true,
    "motionReplication": "Delta",
    "motionRate": 0,
    "motionInterpolation": "Hermite",
    "interpolationDelayMs": 0,
    "maxExtrapolationMs": 100
  }
}
```

| Setting | Description |
| --- | --- |
| `physicsAuthority` | `Server` keeps automatic ownership on the server. `Proximity` delegates loose bodies to nearby clients with handoff cooldowns and stalled-client recovery. Explicit `RigidBody:SetNetworkOwner` and controlled vehicles take precedence in both modes. |
| `solverIterations` | Constraint solver iterations per step (`1`–`16`). Higher values tighten stacks and joints at increased CPU cost. |
| `maxCcdSubsteps` | Maximum continuous collision detection substeps (`1`–`8`) for fast-moving bodies handling multiple impacts in one tick. |
| `playerCollisions` | Enables player `Movement` colliders blocking each other (size from `Movement`, collision group from its root). Disable to let characters pass through one another. |
| `playerPushes` | Allows player movement motors to push dynamic rigid bodies, scaled by `Movement.PushStrength`. Standard rigid-body contacts still resolve through the physics solver. |
| `motionReplication` | `Delta` replicates only changed bodies, repeats the final change twice, and refreshes each body roughly once per second. `Full` replicates every relevant body every pass, increasing bandwidth for resting scenes. Both respect streaming and audiences. |
| `motionRate` | `0` tracks `ReplicationRate`; `1`–`60` sets an independent outgoing motion rate while simulation remains at 60 Hz. |
| `motionInterpolation` | `Hermite` interpolates using velocities and falls back to linear at discontinuities. `Linear` interpolates straight segments. `Snap` displays the latest sample immediately with no extrapolation. |
| `interpolationDelayMs` | `0` adapts playback delay to measured interval and jitter; `1`–`400` sets a fixed delay in milliseconds. |
| `maxExtrapolationMs` | Maximum extrapolation window for late packets (`0`–`250` ms). `0` holds the last pose; higher values mask jitter at the risk of overshooting stops. |

Choose `Server` authority for shared competitive objects (client views of pushes include round-trip latency plus interpolation delay). Choose `Proximity` when local responsiveness for the closest player is preferred and client simulation can be trusted. Ownership handoffs transfer pose and velocity; a client must be in the audience of every body and collider in a mechanism, otherwise manual ownership falls back to the server. Client physics reports are validated per body against owner, authority epoch, collider topology, and motion bounds. Teleporting a controlled vehicle increments its epoch so stale packets cannot revert the teleport.

Server scripts can update selected simulation settings at runtime; clients can read the same settings. An invalid field rejects the entire update:

```luau
local replication = game:GetService("Replication")
replication:SetSimulationSettings({
    motionRate = 30,
    maxExtrapolationMs = 75,
})
print(replication:GetSimulationSettings().physicsAuthority)
```

In Rust games, use `WorldRead::replication` and `WorldEdit::replication_mut` (passing a complete `SimulationSettings` struct):

```rust
use asterune::{MotionInterpolation, WorldEdit, WorldError};

fn tune_motion(world: &mut WorldEdit<'_>) -> Result<(), WorldError> {
    let mut settings = world.read().replication()?.simulation_settings()?;
    settings.motion_rate = 45;
    settings.motion_interpolation = MotionInterpolation::Linear;
    world.replication_mut()?.set_simulation_settings(settings)
}
```

Custom Rust servers can pass `ServerOptions::simulation` at startup or inspect and update settings live with `control.info().wait().await?.simulation` and `control.set_simulation_settings(settings).wait().await?`. Operators can fetch the current `simulation` object from `GET /admin/info` and send updates to `PUT /admin/simulation` (`{}` restores defaults). Changes propagate to connected clients and late joiners, and each new scene initializes from the configured server defaults before scripts run.

## Player-controlled objects

A player controls the `Object` assigned via `Player:Control` on the server (see [Characters](characters.md#control)). Network behavior depends on the `Object`'s components:

- `Object`s with a `Movement` component (such as characters or robots) remain server-authoritative with **client-side prediction**. The client sends unreliable input packets every other tick containing the last 6 ticks of control intent (direction, jump, camera yaw, and values set via `SetInput`). The server buffers 4 ticks before starting, waits up to 6 ticks for a late packet (repeating the last input without jump if missing), and sends authoritative state every other tick (feet position, velocity, yaw, grounded state, mode, component fields marked `predicted = true`, and `SetState` values). The client simulates `Movement` ahead at 60 Hz with 120 ticks of history; if server state diverges by more than 2 cm or 0.1 m/s, the client rewinds to the server state, replays buffered inputs, and fires `Movement.Corrected` with `"Prediction"` and the offset. Custom movement modes execute identically on both client and server.
- Other controlled `Object`s (such as physics-driven vehicles) temporarily delegate physics ownership to the controlling client and return to normal authority afterward. Other clients interpolate the motion reported by the owner.
- Uncontrolled `Object`s follow [Simulation and motion](#simulation-and-motion): simulated on the server by default and interpolated on clients with up to 100 ms extrapolation. Small arrival discrepancies blend out over several frames; teleports snap immediately.

Custom component fields read or written by a custom movement mode participate in prediction when marked `predicted = true` (in Astra component options or Rust `FieldDef::predicted()`).

## Testing in Studio

Use Studio's **Test → Multiplayer** menu to launch local dedicated-server or multi-client sessions on a free local port using staged templates. Verify template availability first with `asterune-studio templates --server` and `asterune-studio templates`. Output and timing appear in the console and profiler.
