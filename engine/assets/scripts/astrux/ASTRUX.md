# Astrux

Astrux renders Astra trees as engine instances. A root owns the mounted tree.
Each component runs setup once and renders when its inputs change. A stable
key preserves the mount, state, and instances when siblings move. Removing
the keyed component closes its scope and releases refs and subscriptions.

```luau
--!strict
local Astrux = require("@asterune/astrux")
local h = Astrux.h

type ButtonProps = {
    read key: string?,
    read label: string,
    read onPress: (number) -> (),
}

local Button = Astrux.component<<ButtonProps>>("Button", function(self)
    local presses = self.state(0)

    local function activate()
        presses.update(function(count)
            return count + 1
        end)
        local onPress = self.props().onPress
        onPress(presses.get())
    end

    return function(props)
        return h("TextButton", {
            Text = `{props.label} ({presses.get()})`,
            [Astrux.Event.Activated] = activate,
        })
    end
end)
```

## Components and lifetimes

Call a component directly with its props, for example
`Button({ label = "Run", onPress = run })`. An `Astrux.Child` can be an
element, text, a number, a component spec, or a nested child list. Use a
boolean or nil for an empty slot.

- `Astrux.component<P>(name, setup, options?)` defines a setup component.
  Setup receives `Astrux.Self<P>` and returns `(P) -> Astrux.Child`.
  Declare cells, callbacks and subscriptions in setup. Read the current
  render's props in the returned function.
- `self.state(initial)` returns an `Astrux.Cell<T>`. Read it with
  `presses.get()`, replace it with `presses.set(0)`, or change it with
  `presses.update(function(count) return count + 1 end)`. Setting an equal
  value leaves the tree alone.
- `self.props()` reads the latest props, including changes skipped by an
  equality predicate. A handler defined in setup can call
  the callback on `self.props().onPress`.
- `self.scope` is the mount's `Runtime.Scope`. For example,
  `self.scope:connect(clock.changed, redraw)` connects for the lifetime of
  the mount.
- `self.afterDraw(run)` runs after each actual draw and its host writes.
  Register `self.afterDraw(function() measure(label.current) end)` in setup
  to measure a ref after the tree commits.
- `self.watch(read, run)` reads the first draw's props and then runs when
  the result changes by Astra equality. Each run gets a fresh child scope.
  It closes the previous child scope before running again. For example,
  `self.watch(function(props) return props.document end, observeDocument)`
  calls `observeDocument(document, scope)` after the draw. Use
  `scope:connect(document.changed, refresh)` in the callback.
- `self.use(store)` subscribes to a `Runtime.Store<T>` for the mount's
  lifetime and returns its getter. Set up `local read = self.use(store)`
  and call `read()` in render. A store change invalidates the component.

An `Astrux.Options<P>` predicate can skip a draw caused by new props. Include
every prop the render or its watches read. The component still draws when
its own cell or store changes.

```luau
type StatusProps = { read text: string }

local Status = Astrux.component<<StatusProps>>("Status", function()
    return function(props)
        return h("TextLabel", { Text = props.text })
    end
end, {
    equal = function(before, after)
        return before.text == after.text
    end,
})
```

Use `Astrux.view<P>(name, render)` for a stateless component.

```luau
local Heading = Astrux.view<<StatusProps>>("Heading", function(props)
    return h("TextLabel", { Text = props.text, TextSize = 20 })
end)
```

## Host elements and refs

`Astrux.h` takes an Instance class, a component descriptor, or
`Astrux.Fragment`, then optional host props and zero or more
children. `Astrux.Props` is the open property dictionary at this boundary.
Keep a component's own props in its named record.

```luau
local label = Astrux.ref<<TextLabel>>()
local tree = h("Frame", { Name = "Panel" },
    Corner { Radius = UDim.new(0, 8) },
    h(Padding, { PaddingLeft = UDim.new(0, 12) }),
    h("TextLabel", {
        Text = "Ready",
        [Astrux.Ref] = label,
        [Astrux.Change.Text] = function(instance)
            print(instance.Name, "changed")
        end,
    }),
    Heading({ text = "Overview" })
)
```

`Astrux.Ref<T>` is a mutable `{ current: T? }`. Give one to a host element
as `[Astrux.Ref]` and Astrux sets it on mount and clears it on removal.
A callback ref receives the mounted value and later nil. Use
`[Astrux.Event.Activated] = activate` to handle an engine signal and
`[Astrux.Change.Text] = onTextChanged` to observe a property.
`[Astrux.Event.KeyDown] = function(key, modifiers) return handled end`
hears a key going down while keyboard focus is on the element or inside
it (the element's `OnKey`): `key` is an `Enum.KeyCode`, `modifiers` is
`{ Ctrl, Shift, Alt }`, and returning true takes the key from everything
else (Tab and arrow navigation, the game's input actions, Studio's
shortcuts). The focused element hears it first, then a focused text box
types it, then the elements around it, innermost first. It runs at once
and must not wait. In Rust it is `El::on_key(KeyCode(274), run)`, which
names the keys it takes.

Focus and screen-reader properties are host props like any other:
`Focusable`, `FocusOrder`, `FocusScope` (`Group`, `Trap`, `Region`),
`ArrowKeys`, `ActiveDescendant` for a list that keeps focus while the user
moves through its rows, and `AccessibleName`, `AccessibleRole`,
`AccessibleHidden`, `AccessibleChecked`, `AccessibleExpanded`,
`AccessibleSelected` and `AccessibleValue`. Name every element that shows
only a glyph:

```luau
h("ImageButton", {
    Image = icons.trash,
    AccessibleName = "Delete",
    [Astrux.Event.Activated] = remove,
    [Astrux.Event.ContextRequested] = openMenu, -- right-click, Menu key, Shift+F10
})
```

`[Astrux.Event.Focused]` and `[Astrux.Event.FocusLost]` restyle a
component on focus; the engine draws the ring itself. In Rust the builders
are `focusable`, `focus_order`, `focus_scope`, `arrow_keys` and
`accessible_name`, `accessible_role`, and so on. See
[`accessibility.md`](../../../../docs/guides/accessibility.md).

Keep a label or tooltip grouping free of extra Instances with
`h(Astrux.Fragment, nil, left, right)` or
`Astrux.createFragment({ left, right })`.

Use a stable, unique sibling `key` for items that can be inserted, removed
or reordered. For GUI layout order, set the corresponding host's
`LayoutOrder`.

## Roots

```luau
local root = Astrux.createRoot(screenGui, "Inspector", { localState = true })
root:render(tree)
root:render(Heading({ text = "Selection" }))
root:unmount()
```

`Astrux.createRoot(parent, name?, options?)` returns an `Astrux.Root`.
`root:render(element)` draws or updates the tree and returns the root.
`root:unmount()` releases it. `root.scope` owns resources that should last
for the entire tree. Destroying the parent also unmounts the root.
`Astrux.mount(tree, screenGui)` creates and draws a root in one call.
`Astrux.unmount(root)` is equivalent to `root:unmount()`.

`Astrux.renders()` counts the trees every root has been asked to draw. Read
it before and after an interaction to prove the interaction drew nothing.

The default root redraws from the top after state changes. Set
`localState = true` in `Astrux.RootOptions` for a tree where changing a
component's cell or store should only draw that component and its output.

## Migrate a hook component

Move the component to `Astrux.component` and move work that belongs to
the mount out of render. Keep the setup function in the component's module
so its identity is stable. Use `Astrux.view` for a pure render.

| Previously | In setup components |
| --- | --- |
| `useState(initial)` | `local value = self.state(initial)`. Read it in render and use `value.set` or `value.update` in handlers. |
| `useEffect(run, { dependency })` | `self.watch(function(props) return props.dependency end, run)`. Register cleanup with the child scope. Use `self.scope` for mount-only resources or `self.afterDraw` for work after every draw. |
| `useScopedEffect` | Take the child scope supplied by `self.watch`, or use `self.scope` for the mount. |
| `useRef(nil)` | A local `Astrux.ref<<TextLabel>>()` in setup. Ordinary local variables hold other private mutable values. |
| `useMemo` | Compute cheap values in render and cache mount-wide work in setup. |
| `useStore(store)` | `local read = self.use(store)` in setup and `read()` in render. |
| `memo(Comp, equal)` | `Astrux.component(name, setup, { equal = equal })`. |
| `h(Comp, props, kids)` | `Comp({ ..., children = { kids } })`. Declare `children` in the props record and forward it where it belongs. |
| `[Astrux.Children] = children` | Pass children as arguments to `h` or through the component's typed props. |

Hook components run on `@asterune/hooks`, a package of its own over
Astrux: its `createElement` takes function components as well as what `h`
draws, and it provides `useState`, `useEffect`, `useScopedEffect`,
`useRef`, `useMemo`, `useStore`, `memo`, `shallowEqual` and `deepEqual`.
Positional hooks keep differently typed state in one list, so the package
reads it back through one documented cast; code that builds with setup
components (Studio, the core interface) never loads it. Use field-by-field
predicates for new components so the values that govern redraws are
explicit.
