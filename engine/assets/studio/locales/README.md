# Studio locales

UI code references stable, lowercase IDs (`common.actions.save`). English wording
lives here; changing a value does not require renaming keys or editing call sites.

```text
locales/
  en/                         English source copy
    common.json               Shared actions, states, and labels
    plugins.json              Plugin management and permissions
    settings/
      graphics.json           Graphics settings
      language.json           Language settings and language names
  de/                         Partial German translations
    common.json
  _meta/
    languages.json            Locale names, fallback chains, and CLDR rules
    templates/                Generated translator references, by feature
      common.json
      settings/graphics.json
```

Every feature file has this format:

```json
{
  "language": "en",
  "messages": {
    "common.actions.save": "Save",
    "common.actions.cancel": "Cancel"
  }
}
```

Keys belong to the file's namespace: `plugins.*` in `plugins.json`,
`settings.graphics.*` in `settings/graphics.json`. Messages are sorted by ID.
Empty or missing translations fall back through the locale chain to English.
Only create translated feature files that contain needed translations; an empty
`common.json` keeps an untranslated locale available. Locale folders are embedded
automatically at build time. Keep them in sync with `_meta/languages.json`.

Use names that describe a message's role and meaning, such as
`plugins.permissions.requested`, `plugins.states.disabled`, and
`assets.import.extension_mismatch`. Shared actions use `common.actions.*`;
feature-specific labels, actions, states, and errors remain in their feature.
Distinguish meanings with IDs (`common.actions.open` and `common.states.open`)
rather than context buckets. Keep existing IDs stable when editing wording.

To add a message, add its English definition first, then use `tr("feature.id")`
in Astra or `tr!("feature.id")` in Rust. Use `mark` in tables built at module load
and translate when displayed, or use `I18n.lazy`. Pass named ICU arguments at the
call site. Preserve argument names, number formats, plural/select cases, and
conditions when editing copy.

From `crates/studio/`:

- `cargo run -- i18n extract` validates source references and arguments,
  preserves English edits, regenerates `_meta/templates/`, and prunes obsolete
  translations. Invalid sources or catalogs prevent writes.
- `cargo run -- i18n check [code ...]` validates catalogs, including English.
- `cargo run -- i18n stats` reports translation coverage.
- `cargo run -- i18n audit [--loose] [file ...]` finds untranslated UI text.

Templates include each stable ID, English source message, argument names, source
files, and translator notes. Edit locale files rather than generated templates.

User overrides use the same `<code>/<feature>.json` layout under the translations
folder shown in Settings. A single `<code>.json` is also supported; feature files
override it. The `language` field must match the locale. Both layouts use stable
IDs; older catalogs keyed by English sentences must migrate their keys. Duplicate
keys, mismatched language codes, and misplaced namespaces are reported.
