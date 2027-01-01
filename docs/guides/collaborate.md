# Collaborate

**Collaborate cannot be used yet, because its server is not available.** This page describes the work-in-progress Studio features, which may change before release. To work with others today, keep the project in Git (see [Projects in Git](projects-in-git.md)).

Collaborate enables real-time multi-user editing of a single project in Studio. Changes to scenes, scripts, terrain, assets, and settings synchronize live across participants, along with presence indicators, chat, comments, history, and branching.

Projects will be hosted on `asterune-collaborate`, a server you run yourself on a LAN machine, a VPS, or behind an existing reverse proxy (see [Running a Collaborate server](collaborate-self-hosting.md)). There is no central hosted service or Asterune account requirement. For internal protocol and architecture details, see [Collaborate design](../technical/collaborate-design.md).

Collaborate is experimental and disabled by default. Enable it under **Settings → Advanced → Experiments → Collaborate**. When disabled, Studio hides all Collaborate UI (ribbon tab, panels, Settings page, and Home page), makes no network connections, and rejects invite links. An already-connected project stays live until closed.

Each collaborator's local copy remains a standard project folder kept in sync with the server. The server does not host Git: commit and push your folder normally if you track the project in version control (see [Projects in Git](projects-in-git.md)). External changes from `git pull` are picked up like any outside edit and broadcast to the team.

## Connecting

- **Join with invite link…** (Home → Collaborate): Paste an invite link from a teammate. On servers without identity providers, the link creates an account and signs Studio in directly. On servers configured with GitHub, Google, or OpenID Connect, Studio opens a browser to authenticate.
- **Add server…** (Home): Connects to a server where you already have an account. Selecting **Open** on a listed project copies it into `~/Documents/Asterune/<name>` (or a chosen folder) and starts syncing.
- **Share with your team** (Collaborate flyout on a local project): Selects a server, names the project, uploads it, and converts the folder into a Collaborate project in place. Studio then asks you to [trust the project](capabilities.md#project-trust) again.
- **Link another device**: On servers without identity providers, open Home, select **Link another device** under the server to generate a 10-minute device code, then enter that code on the second machine and choose **Sign in with the code**.

`asterune://` links launch Studio on Linux, Windows, and macOS. On macOS, opening a link starts Studio if it is not running, but does not forward the link to an already-open instance.

## Workspace layout

In a Collaborate project, the title bar displays:
- **Active collaborators** (excluding yourself) and a connection status dot: green when live, blue while uploading edits or in read-only mode, amber when offline or when clashes exist, and gray while connecting. Clicking opens the **Collaborate flyout** with participant actions (**Follow**, **Go to**, **Message**, profile), **Invite people**, **Spotlight me**, camera/pointer visibility toggles, and links to **People**, **History**, and **Settings → Collaborate**.
- **Branch selector** (`main ▾`): Click a branch to switch, use its `⋯` menu to **Switch**, **Review and merge**, or **Delete**, create a new branch, or click **Merge into its parent** when working on a non-main branch.
- **Chat**: Displays an unread count badge and opens a flyout with **Chat** and **Comments**; click `↗` to detach into a dockable panel.

Flyouts remain open during interaction and close when clicking outside, pressing `Esc`, or clicking their toggle button again.

The ribbon's **Collaborate** tab groups all controls in one place, opening flyouts directly below their buttons:
- **Collaborate**: **People** (Collaborate flyout), **Invite people**, **Settings**.
- **Talk**: **Chat**, **Comments**, **Comment here**, and the **Comment pins** toggle.
- **Branches**: Branch selector, **New branch**, **Merge into the parent**.
- **History**: Timeline flyout (`↗` detaches to a panel).
- **Panels**: Show or hide **People**, **Chat**, **Comments**, and **History**.
- **You**: **Follow ▾**, **Spotlight me**, and toggles to hide your camera or pointer.

Collaborate panels (**People**, **Chat**, **Comments**, **History**, and **Merge** for branch review) dock independently so you can arrange them side by side. The **People** panel lists active participants, recent activity, unresolved clashes, and active Collaborate Test sessions. Server connections, members, invites, and project locking live in **Settings → Collaborate**.

Viewport and Explorer context menus include team actions: **Comment here** (or **Comment on this**), **Open its comments** when comments exist, **Send to chat** (inserts a link to the selection in chat), indicators showing who else has the item selected, and a **People here** submenu (**Go to**, **Follow**, **Message**).

## Real-time editing and presence

- **Synchronized state**: Objects and properties, scripts and text files (character-by-character collaborative editing), terrain and foliage strokes, animations, curves, graphs, materials, imported and fractured meshes, images and other assets, project settings, input mappings, and packages sync across all participants. Local editor state (selection, camera, panel layout, and pick lock) stays private.
- **Per-user undo**: `Ctrl+Z` reverts only your own edits and leaves fields modified more recently by other users untouched.
- **Viewport presence**: Each collaborator appears as a colored avatar at their camera orientation, dimming when idle and collapsing into clustered directional edge chips (`Ana +2`) when off-screen. Clicking an avatar or chip flies to their camera, hovering shows their name, and right-clicking opens **Go to**, **Follow**, **Message**, and **Profile**. Remote pointers render over surfaces with a label, remote selections and gizmo drags outline in the collaborator's color, and text carets appear in the script editor. **Follow** syncs your camera to another user; **Spotlight me** prompts everyone to follow your camera until stopped.
- **Chat**: Supports Markdown (bold, italics, `code`, code blocks, quotes, lists, links), an `Aa` formatting bar operating on the caret or selection, `@` mentions, and links to selected `Object`s, scripts, comments, and history entries. Consecutive messages from the same user group under one avatar; hover a message to react, reply, edit, or delete (edits and deletions sync to everyone). `Enter` sends; `Shift+Enter` inserts a newline.
- **Comments**: Pin to `Object`s, viewport locations, script lines, and files. Threads show their target (for example, `"on Door_03"`), support Markdown, replies, reactions, edits, and resolution. In the viewport, threads appear as speech bubbles tinted in the author's color (toggle via **Comment pins** in the Collaborate tab). Filter the **Comments** panel by **Open**, **Mine**, **Mentions**, **This scene**, or **Resolved**.
- **Reactions and emoji**: Rendered as Twemoji images across reactions, chat messages, replies, comment previews, and cursor chat, with a searchable emoji picker. Messages containing 1 to 3 emoji render larger. Press `/` in the viewport to display cursor chat at your pointer.
- **Inbox notifications**: Mentions, replies, and Collaborate Test invites appear in the inbox.
- **Agents**: An agent connected to your Studio via [MCP](studio-mcp.md) acts under your identity: teammates see it with your color, its edits enter your undo stack, and it can read presence and history.

## Offline editing and conflicts

If the server connection drops, Studio queues edits locally in `.asterune/` and syncs them upon reconnection, even across Studio restarts. If another user modified the same field or deleted an item you edited while offline, your edit is held as a **clash** so neither change is overwritten silently. The **People** panel lists each clash with both values and lets you choose **Keep mine** or **Keep theirs** individually or in bulk.

## History

The **History** panel groups bursts of edits by day and hour, showing the author, timestamp, and named versions. Filter by everyone, your own edits, or edits touching the selected `Object`. Each entry supports:
- **Restore to here**: Reverts the project to the state after that entry by applying new undoable edits (history remains linear).
- **Undo this change**: Reverts only that edit burst while preserving subsequent edits to the same items.
- **Preview**: Opens a read-only view of the project at that point with a banner to restore or exit preview.

Use **Save version…** to create a named checkpoint. **Show who wrote each line** highlights script lines by author.

## Branches

Select **New branch** in the branch selector to fork the current workspace on the server; switching branches reopens your project folder on that branch. **Review and merge** lists every change introduced on the branch since divergence, flags conflicts with changes made on the target branch, lets you pick or skip individual changes, provides **Before** and **After** previews, and merges the result as a single undo step. Branches always merge into their parent. Collaborate branches live on the Collaborate server and are independent of Git branches.

## Collaborate Test

**Collaborate Test** launches a shared playtest of the active workspace (`main` or a branch). Teammates on the same workspace can join from the inbox or the Collaborate flyout; users on another branch switch workspaces first. Game traffic relays through the Collaborate server, requiring no router or firewall port forwarding. Use **Restart with latest** to apply subsequent edits to the test session, or **End** to stop it for everyone.

## Roles and permissions

| Role | Permissions |
| --- | --- |
| **Member** | Full project access: edit, comment, branch, merge, and host Collaborate Test sessions |
| **Admin** | All member permissions plus server management: invites, member roles, and project edit locks |

**Settings → Collaborate** contains:
- **This project**: Invite link and, for admins, a **Lock editing** switch with a custom reason displayed to all users (when locked, only admins can edit).
- **Servers**: One row per server with a `⋯` menu (**Refresh**, **Link a device**, **Sign out**, **Forget**) and its project list, plus buttons to join via invite link or add a server.
- **Admin controls**: Member list (promote/demote role, remove; shows the first 8 members with a search bar and **Show all** when more than 8 exist), **Invite** generator (role, max uses, and expiration), and active open invites collapsed under one row.

The server enforces keeping at least one admin. Connected agents inherit their owner's permissions.

## Limitations

- Adding or removing scenes (in Studio or on disk) syncs across collaborators. Objects from a removed scene remain in history and can be restored, and Studio does not delete a scene from disk while a collaborator has it open.
- History **Preview** displays the currently open scene and any scene opened while previewing; modified files and terrain are listed and become visible once restored.
- **Undo this change** operates on one burst at a time; if later edits completely overwrote that burst, nothing remains to revert.
- Studio bundles 444 Twemoji images; unsupported emoji fall back to the system font (typically an empty box). Pasting images into chat or comments is not supported.
- A merge review's **After** preview displays only the currently open scene; changes in other scenes, files, and terrain are listed and take effect upon merge. Undoing a merge reverts Objects but not terrain or foliage strokes. Branches cannot be renamed, cannot be deleted while active or while child branches exist, and `main` cannot be deleted.
- Collaborate Test relays game traffic over the server's TCP connection, which stalls more noticeably on lossy networks than direct UDP.
- Comments attached to lines in a script file do not follow the file if it is renamed.
