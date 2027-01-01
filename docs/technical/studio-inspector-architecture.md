# Studio Inspector architecture

Studio selects Inspector pages and actions from the current focus target. See the [Studio Inspector guide](../guides/studio-inspector.md) for editing and navigation.

## Subjects

An Inspector focus target is represented as a subject string (`shell/Subject.astra`, mirrored for MCP in `crates/studio/src/host/subject.rs`):

| Subject | Target |
| --- | --- |
| `instance:<id>`, `instance:<id>/<Component>` | An instance, or one of its components |
| `asset://<path>` (`asset://` is the library root folder) | A project asset by content ID |
| `asset://<graph>#node=<id>`, `asset://<graph>#<Output>` | A texture graph node or output |
| `generated://…` | A Studio-generated image |
| `bake:<path>` | A lighting bake |
| `problem:<key>`, `task:<id>`, `code:<id>`, `package:<row>` | A problem entry, task, script/code file, or package row |
| `setting:<page>:<id>` | A settings entry |
| `foliage:<index>` | A foliage type in the active Foliage view |
| `point:<curve>:<index>` | A 0-based point on a Curve |
| `key:<keyframe>` | A keyframe in the open animation clip |
| `scene:`, `scene:<key>` | The currently open scene, or a specific scene in the game |

## Registering pages and focus

Features do not import or depend on the Inspector directly. Instead, `shell/InspectorWiring.astra` registers page providers, action providers, and selection-to-focus bindings:

```lua
inspector.register(scope, "asset", function(subject)
	return MyFeatureInspect.page(service, subject) -- nil: not mine
end)
inspector.registerActions(scope, function(subject, page)
	return service.actions(subject) -- { { key, label, icon, run } }, or nil
end)
follow(focus, scope, service.subscribe, function()
	return service.chosen() -- a subject, or nil
end, function(subject)
	focus.set({ subject }, "MyFeature")
end)
```

Multiple providers can register for the same subject kind. Resolution runs in reverse registration order (most recently registered first), falling through to the next provider whenever a provider returns `nil`. For example, the texture graph provider claims open `.texgraph` assets, the material provider claims material files, and the generic asset provider handles all remaining files. A provider may also override an `Object` (such as the open animation graph); all other `Object` instances fall back to standard component cards.

## Page descriptor

A page returned by a provider (`features/inspector/Inspector.astra`) supports the following fields:

- Header: `title`, `kind`, `detail`, `icon`, `tint`, `badge`, and `picture`.
- `groups`: component-style cards, each with an optional `icon` and `notes` (`doc`, `warning`, and `fact` lines). Row types include `bool`, `number` (`min`, `max`, `unit`), `select` (`options`), `text`, and `vector3`; any row may set `readOnly`. Value edits invoke `onChange(name, value)`. A row's `action` button and a `removable` row's `×` button invoke `onAction(name, id)` (`"remove"` for `×`).
- `lead` and `tail`: custom draw blocks rendered above and below `groups` (such as thumbnails, previews, or code views), each implementing `{ height(width), draw(width) }`.
- `body`: a custom draw function replacing `groups` entirely, receiving the available area and the Inspector's tooltip `report` callback.
- `facets = false`: suppresses the **Made from** and **Used by** dependency sections beneath a `groups` page.
- `onRename`: enables inline renaming from the header.

## Element names and lifecycle

UI tests and agents locate Inspector controls using fixed element names:

- **Tools** button: `SubjectTools`
- **Tools** menu items: `MenuEntry_<key>`
- Number input fields: `Field_<label>`
- Group cards: `Group_<name>`

Pages are reconstructed whenever focus changes, feature state updates, or the active place changes, so a page always reflects live state. Every icon name referenced by a page must exist under `engine/assets/icons`; referencing an unknown icon aborts rendering of the entire Inspector panel.
