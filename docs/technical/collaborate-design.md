# Collaborate architecture

Collaborate synchronizes edits between Studio clients through a shared server. For user documentation, see [Working together](../guides/collaborate.md). The server and its repository are [not available yet](../guides/collaborate-self-hosting.md).

## Components

| Location | Responsibility |
| --- | --- |
| `crates/collaborate-protocol` (`asterune-collaborate-protocol`) | Shared, I/O-free core by default: records, operations, `apply`, clash detection, sequencer, state hash, text and JSON documents, client session, merge engine, and wire codec. Studio and the server execute operations with this same crate. The `client` feature adds I/O: `Api` (HTTP), authentication, `TokenStore`, `Link` (socket thread), and `Replica` (session, link, and pending log). |
| `crates/studio-document/src/document/collaborate.rs` | Bridge between `InstanceArena` and Collaborate records: diff capture, remote apply, per-user undo, and Collaborate history. |
| `crates/studio/src/collaborate/` and `host/collaborate*.rs` | Studio integration: server connections and sign-in (`CollaborateHub`), live link, project-folder mirror, presence, chat and comments, history, branches, and administration. Each `host/collaborate_*.rs` defines a host domain generated into `host/generated/Collaborate*Host.astra`. |
| `engine/assets/studio/features/collaborate/` | Studio UI for Collaborate features. |
| `crates/net-relay` | `net` transport layered over the Collaborate Test relay. |
| `asterune-collaborate` repository | Server implementation: `crates/core` (configuration, HTTP, SQLite, blobs), `auth`, `workspaces` (one actor per open workspace), and the `asterune-collaborate` binary. |

## Shared state model

A **workspace** (a project's `main` or a branch) stores four content categories (`model.rs`):

1. **Records**: every persisted instance in scene-file representation: `Record { id, class, parent, fields }`, where `Field` is `Name`, `Order`, `Scene`, `Locked`, `Property`, `Attribute`, `Tag` (set membership), `Component`, or `ComponentProperty`. Field values use canonical scene-file JSON so the server needs no class schema and concurrent edits to different properties on the same component both apply cleanly.
2. **Text documents** (`yrs`, wrapped in `TextDoc`): script sources keyed by their record ID, plus all other project text files.
3. **JSON documents** (`asterune.json`, `settings.json`, `input.json`, and similar config files): last-writer-wins per leaf path.
4. **Files and regions**: binary files stored as `FileEntry { blob, size }` by content hash. Terrain and foliage strokes are stored as **region deltas** (additive density, materials, and point additions/removals) that are opaque to the server.

Editor-local state such as the Selection service and pick locks (`editor_locked`) is never replicated as records. Record IDs match each instance's `unique_id`. Service IDs are derived deterministically from the project and service name (and the scene for per-scene services), so all replicas agree on service IDs without coordination.

## Operations and sequencer

```text
Op = Create { records } | Delete { id } | Move { id, parent }
   | Set { id, field, value? } | Text { doc, update? }
   | Json { doc, path, value? } | File { path, entry? } | Region { region, delta }
```

Clients submit operations in numbered **batches**, scoped per *replica* (a random ID assigned per local clone of the project). The server's `Sequencer` (`sequencer.rs`) assigns each accepted batch the next `seq` and persists it via group commit **before** acknowledging the sender and broadcasting it to other clients. A retransmitted batch with a previously seen batch number is ignored as a duplicate.

- Validation checks structural invariants (IDs, parent cycles, payload sizes) and whether the workspace is locked (`perm.rs`, via a `Permissions` trait implemented by the server; roles gate administration rather than edits). Permission failures, ID collisions, and size violations reject the entire batch. An operation targeting a record deleted by another client is skipped while the rest of the batch applies.
- Client session (`session.rs`) presents `confirmed + pending replayed` using `imbl` persistent maps. Incoming remote entries apply to confirmed state and pending operations replay on top, keeping local edits visible until acknowledged. Rejection rollback and reconnect rebase use the same replay path.
- Batch splitting: the client splits large edits into batches of roughly 1 MB (`op::split`, emitting parent records before children on large creates). Any single operation exceeding the server's 4 MB limit is rejected with `Reject::TooLarge`.

## Offline edits and clashes

Pending batches are appended to `.asterune/collaborate/pending.log` before being displayed so a crash does not lose local work. A batch submitted after an offline period, or more than 30 seconds (`STALE_MS`) after creation, is tagged `offline`. The sequencer compares each operation against keys written by other replicas after the batch's `base_seq` (`clash.rs`). Any operation that would overwrite another user's write or modify a deleted record is held as a `Clash` (storing local value, remote value, author, and timestamp) instead of applied. Choosing **Keep mine** resubmits the operation as a live batch; **Keep theirs** drops it. Text documents never clash because the CRDT merges concurrent edits.

## Studio bridge

- Capture (`collaborate_capture`): diffs `InstanceArena` against the last transmitted state (`InstanceArena::differences`, O(changed) via chunk pointers), builds before/after records in parallel, and emits field-level operations. Individual editor tools do not call sync hooks. New instances receive their `unique_id` during capture. Terrain and foliage strokes become region deltas, and script source edits map to text documents.
- Remote apply (`collaborate_apply`): reconciles the arena with modified records (`make_match`), recording changes as `ChangeKind::Remote` rather than undo steps. Active previews (such as a drag operation) defer remote updates until the preview ends unless a remote update deletes the edited target.
- Undo (`collaborate_step`): restores the pre-step value for each field modified by the step only where the field still holds the value that step wrote. Collaborate documents never restore full document snapshots.
- Filesystem mirror: Studio mirrors shared state to the project directory using the standard solo-project file layout so Git, the CLI, and external editors work directly. External edits to mirrored files are captured through the same pipeline as Studio edits.

## State hash

`hash.rs` maintains a multiset hash: each record, JSON document, file entry, and region delta chain hashes independently, and each section hash is the lane-wise wrapping sum of its entries. Adding or removing an item is O(item) and independent of insertion order. Text documents are hashed on demand. Client and server compare hashes at every acknowledged checkpoint. On a mismatch, the server sends `Diverged`, and the client reloads from a snapshot with `have_seq = 0` and resubmits its unacknowledged batches. This hash detects accidental divergence and is not intended to be cryptographically adversarial-resistant.

## Wire protocol

Each open project maintains one WebSocket connection (`/collaborate/v1/socket`) carrying bincode frames whose first byte is the protocol version (`wire.rs`: `PROTOCOL`, `OLDEST_PROTOCOL`). Large transfers (snapshots, resumable blob uploads, and history states) use HTTP.

1. The client sends `Hello { protocol, studio_version, formats, token, project, workspace, have_seq, replica, name }`.
2. The server responds with `Welcome` and all entries since `have_seq`, or instructs the client to fetch a snapshot if it is more than 5,000 entries behind. Otherwise it returns `Refused { code, message }` (for an incompatible SDK or scene format, missing access, or an unknown workspace).
3. After handshake, the client sends `Submit`, `Presence`, `Chat` (`ChatEdit`, `ChatDelete`, `ChatReact`, `ChatRead`), `Comment`, `Reaction`, `History`, `Inbox`, `CollaborateTest`, `Admin`, `Agent`, `Branch`, `Merged`, `DeleteBranch`, and `Ping`. The server sends `Entries`, `Ack`, `Reject`, `Presence`, `Joined`/`Left`, `Chat`, `Thread`, `Reaction`, `History`, `Inbox`, `CollaborateTest`, `Rules`, `Branches`/`Branched`, `MembersChanged`, `Notice`, and `Pong`.

**Versioning**: protocol enums only evolve by appending new variants, and golden tests in `wire.rs` lock every message's binary encoding. Servers support versions `OLDEST_PROTOCOL` through `PROTOCOL`. Clients with an unsupported protocol version are disconnected with WebSocket close code `CLOSE_PROTOCOL` (4001) and a reason indicating which side must update. Clients that receive a frame with an unsupported protocol version report the same error without attempting to decode it. Increment `PROTOCOL` for any change an older peer cannot decode, and retain the previous version in `OLDEST_PROTOCOL` for one release cycle.

## Server architecture

Each active workspace runs as a single Tokio task (`asterune-collaborate/crates/workspaces/src/workspace.rs`) owning its sequencer, presence table, and client connections. On each loop turn, the task drains up to 256 queued commands, applies them in memory, commits once (operation rows, replica batch numbers, and side jobs), and only then sends acknowledgments and broadcasts entries. A failed commit closes the workspace without acknowledging any batch.

Workspaces write snapshots every 2,000 entries, on client join, and on shutdown. Loading a workspace restores the latest snapshot and replays subsequent log entries. Presence updates are coalesced per recipient and flushed every 33 ms. A client whose outbound queue fills is disconnected and catches up on reconnect.

## Tests

```sh
cargo nextest run -p asterune-collaborate-protocol                     # unit, goldens, convergence
cargo run --release -p asterune-collaborate-protocol --example soak -- --minutes 30
cargo nextest run -p asterune-studio-document collaborate::            # bridge across two documents
cargo nextest run -p asterune-studio collaborate                       # Studio against a real server

# In the asterune-collaborate repository:
cargo test --workspace                                                 # server, fault injection, versions
```

The convergence harness verifies every client's final state against an independent replay of the server's committed sequence. Studio's `host::tests::collaborate` suite launches a real `asterune-collaborate` binary (from `ASTERUNE_COLLABORATE_BIN` or `../asterune-collaborate`) and drives two Studio hosts against it.

Two ignored capture tests exercise the Collaborate UI offscreen:

- `collaborate_gallery` has two Studio instances collaboratively build a small level and captures each user's view of the other's selection, avatar, pointer, and the **People** panel.
- `collaborate_ui_tour` (using the same `ASTERUNE_CAPTURE` directory) captures every Collaborate surface: title bar, flyouts, **People**, **Chat**, and **History** panels, History preview, chat interactions (hover, reply, formatting bar, emoji picker, long draft), **Settings → Collaborate**, the ribbon's **Collaborate** tab, branch menus, and an avatar face-to-face with its context menu from the second Studio instance.

```sh
ASTERUNE_CAPTURE=target/collaborate-gallery cargo test -p asterune-studio --lib collaborate_gallery -- --ignored
```

## Benchmarks

`collaborate_bench` (ignored, in `crates/studio-document`) measures client performance budgets at 1M instances, and `tests/bench.rs` in the server repository measures server budgets. Both print measured values alongside their target limits.
