import { existsSync, readFileSync } from 'node:fs'
import { join, resolve } from 'node:path'
import { declarations } from './declared.mjs'

const repo = resolve(process.cwd(), '..')
const read = (path) => readFileSync(join(repo, path), 'utf8')
const json = (path) => JSON.parse(read(path))

const exported = json('docs/src/data/engine.json')
const words = Object.fromEntries(['classes', 'members', 'types', 'enums', 'signatures'].map((name) => [name, json(`docs/reference/${name}.json`)]))
const surface = json('crates/game-core/astra-api.json')
const declared = ['astra', 'engine-prelude', 'engine'].map((name) => declarations(read(`crates/luau-lang/defs/${name}.d.astra`)))

const astra = (text) => text
  ?.replace(/\[(`[^`]+`)\]/g, '$1')
  .replace(/`Variant::Nil`/g, '`nil`')
  .replace(/`(?:\w+::)+(?:set_)?(\w+)`/g, (_, name) => `\`${/^[a-z]/.test(name) ? name.replace(/(?:^|_)([a-z])/g, (_, c) => c.toUpperCase()) : name}\``)

const spelled = (text) => text?.split(/(`[^`]*`)/).map((part, at) => at % 2 ? part : part
  .replace(/\b([Cc])entre/g, '$1enter').replace(/\b(\w*)metre/g, '$1meter').replace(/\b([Cc])olour/g, '$1olor').replace(/\b([Bb])ehaviour/g, '$1ehavior')).join('')
const sentence = (text) => text && /[\w)`]$/.test(text) ? `${text}.` : text

const type = (text) => (text ?? 'any').replace(/\bEnum_(\w+)/g, 'Enum.$1')
function returns(text) {
  const value = (text ?? '').trim()
  if (!value || value === '()') return '()'
  let depth = 0
  const several = [...value].some((c, at) => {
    if (c === '>' && value[at - 1] === '-') return false
    if ('({[<'.includes(c)) depth++
    if (')}]>'.includes(c)) depth--
    return c === ',' && depth === 0
  })
  return several ? `(${value})` : value
}
const params = (list) => `(${(list ?? []).map((p, at) => p.type.startsWith('...') ? p.type.replace(/^\.\.\./, '...: ') : `${p.name ?? `arg${at + 1}`}: ${type(p.type)}`).join(', ')})`

function member(raw) {
  const out = { name: raw.name, kind: raw.kind }
  if (raw.kind === 'event') out.call = params(raw.parameters)
  else if (raw.valueType && raw.kind !== 'property') Object.assign(out, { kind: raw.kind === 'constant' ? 'constant' : raw.kind, type: type(raw.valueType) })
  else if (raw.kind === 'property') out.type = type(raw.valueType)
  else out.call = `${params(raw.parameters)}: ${returns(type(raw.returns))}`
  if (raw.summary) out.docs = raw.summary
  if (raw.default != null && raw.default !== 'nil' && raw.default.length < 90 && !raw.default.includes('\n')) out.default = raw.default
  if (raw.readOnly && raw.kind === 'property') out.readOnly = true
  if (raw.deprecated) out.deprecated = true
  if (raw.security && raw.security !== 'None') out.security = raw.security
  if (raw.threadSafety === 'ReadParallel' || raw.threadSafety === 'WriteParallel') out.parallel = true
  if (raw.replicated) out.replicated = true
  if (raw.serialized) out.saved = true
  return out
}
const members = (list) => list.filter((m) => m.scriptable !== false).map(member)
const same = (a, b) => a.kind === b.kind && a.call === b.call && a.type === b.type
function refine(list, by) {
  for (const more of by) {
    const known = list.find((m) => m.name === more.name)
    if (!known) { if (!more.name.startsWith('[')) list.push(more); continue }
    if (more.call) { delete known.type; known.call = more.call }
    else if (more.type && more.kind === 'event') known.call = `(${more.type.replace(/^AstScriptSignal<?|>$/g, '')})`
    else if (more.type) known.type = more.type
    if (more.docs) known.docs = more.docs
    if (more.readOnly) known.readOnly = true
  }
}

const held = new Map(surface.classes.map((raw) => [raw.name, {
  name: raw.name, superclass: raw.superclass, creatable: raw.creatable, service: raw.service,
  replicated: raw.replication !== 'Never', members: members(raw.members),
}]))
// Reflection flattens inherited members onto concrete classes; hoist shared members back to base classes.
const inherits = (c, base) => { for (let at = c; at; at = held.get(at.superclass)) if (at.superclass === base) return true; return false }
const depth = (c) => c.superclass && held.has(c.superclass) ? 1 + depth(held.get(c.superclass)) : 0
for (const base of [...held.values()].filter((c) => !c.creatable && !c.service).sort((a, b) => depth(a) - depth(b))) {
  const under = [...held.values()].filter((c) => inherits(c, base.name) && (c.creatable || c.service))
  if (under.length < 2) continue
  for (const m of under[0].members) {
    const each = under.map((c) => c.members.find((other) => other.name === m.name && same(m, other)))
    if (each.includes(undefined) || base.members.some((known) => known.name === m.name)) continue
    const { default: value, ...rest } = m
    base.members.push({ ...rest, ...(value !== undefined && each.every((other) => other.default === value) && { default: value }) })
  }
}
for (const entry of declared.flat()) if (entry.form === 'class' && held.has(entry.name)) refine(held.get(entry.name).members, entry.members)

const ancestry = (name) => {
  const line = []
  for (let at = held.get(name); at; at = held.get(at.superclass)) line.push(at.name)
  return line
}
for (const base of held.values()) for (const m of base.members) if (m.kind === 'property' && m.default === undefined) {
  const values = new Set([...held.values()].filter((c) => inherits(c, base.name)).map((c) => c.members.find((other) => other.name === m.name)?.default).filter((value) => value !== undefined))
  if (values.size === 1) m.default = [...values][0]
}
const familyOf = new Map(exported.members.map((m) => [`${m.class}.${m.name}`, m]))
const icons = Object.fromEntries([...read('engine/assets/studio/catalogs/ClassIconTable.astra').matchAll(/^\t(\w+) = \{ icon = "([^"]+)", tint = "([^"]+)" \}/gm)].map(([, name, icon, tint]) => [name, { icon, tint }]))

export const classes = [...held.values()].map((c) => {
  const above = new Set(ancestry(c.name).slice(1).flatMap((name) => held.get(name).members.map((m) => m.name)))
  const placed = exported.classes[c.name] ?? {}
  const own = c.members.filter((m) => !above.has(m.name)).map((m) => {
    const known = ancestry(c.name).map((name) => familyOf.get(`${name}.${m.name}`)).find(Boolean)
    const range = placed.ranges?.[m.name]
    return {
      ...m, docs: m.docs ?? (known?.docs || undefined),
      ...(known?.yields && { yields: true }), ...(known && { rust: known.rust }), ...(range && { range }),
    }
  })
  const { ranges, ...place } = placed
  const inherited = new Map(ancestry(c.name).slice(1).reverse().flatMap((name) => held.get(name).members.map((m) => [m.name, m])))
  const defaults = c.members.filter((m) => m.default !== undefined && inherited.has(m.name) && inherited.get(m.name).default !== m.default).map((m) => ({ name: m.name, default: m.default }))
  return { ...c, defaults, ...(!c.creatable && !c.service && [...held.values()].some((other) => other.superclass === c.name) && { abstract: true }), ...icons[c.name], ...place, members: own }
}).sort((a, b) => a.name.localeCompare(b.name))

const dataTypes = new Map(surface.dataTypes.map((raw) => [raw.name, raw]))
const HANDLE = new Set(['Kind', 'Object', 'Changed', 'GetPropertyChangedSignal'])
const components = exported.components.map(({ fields, events, ...about }) => {
  const raw = dataTypes.get(about.name)
  const order = new Map(fields.map((f, at) => [f.name, at]))
  const own = members([...raw.constructors, ...raw.members]).filter((m) => !HANDLE.has(m.name) && m.name !== 'Added' && m.name !== 'Removed')
  for (const m of own) {
    const shown = fields.find((f) => f.name === m.name) ?? events.find((e) => e.name === m.name)
    const known = familyOf.get(`${about.name}.${m.name}`)
    m.docs = shown?.docs ?? m.docs ?? known?.docs
    if (shown?.unit) m.unit = shown.unit
    if (shown?.range) m.range = shown.range
    if (known) m.rust = known.rust
  }
  own.sort((a, b) => (order.get(a.name) ?? 99) - (order.get(b.name) ?? 99))
  return { ...about, members: own }
})
const isComponent = new Set(components.map((c) => c.name))

const INTERNAL = /^(Ast(Dev|Console|Host)$|StudioHost|Settings[A-Z]|SystemDefinition$|Enum_)/
const types = [...dataTypes.values()].filter((raw) => !isComponent.has(raw.name) && !INTERNAL.test(raw.name)).map((raw) => ({
  name: raw.name, constructors: members(raw.constructors), members: members(raw.members),
  operators: raw.operators.filter((op) => !['__tostring', '__type', '__index', '__newindex', '__namecall'].includes(op)),
}))
const libraries = []
const functions = []
for (const entry of declared.flat()) {
  const { form, ...rest } = entry
  if (INTERNAL.test(entry.name)) continue
  if (form === 'function') functions.push({ ...rest, kind: 'function' })
  else if (form === 'table') {
    if (held.has(entry.name)) held.get(entry.name).statics = entry.members
    else if (entry.members) libraries.push(rest)
    else functions.push({ name: entry.name, kind: 'property', type: entry.type, docs: entry.docs })
  } else if (held.has(entry.name) || isComponent.has(entry.name) || libraries.some((l) => l.name === entry.name)) continue
  else {
    const type = types.find((t) => t.name === entry.name)
    if (type) { refine(type.members, entry.members ?? []); type.docs ??= entry.docs }
    else types.push({ constructors: [], members: [], operators: [], ...rest })
  }
}
for (const c of classes) if (held.get(c.name).statics) c.statics = held.get(c.name).statics
for (const type of types) type.members = type.members.filter((m) => !type.constructors.some((c) => c.name === m.name))
const byName = (a, b) => a.name.localeCompare(b.name, 'en', { sensitivity: 'base' })
for (const list of [types, libraries, functions]) list.sort(byName)

function describe(entry, about) {
  entry.docs = about ?? sentence(spelled(entry.docs ?? entry.summary))
  for (const list of [entry.members, entry.constructors, entry.statics]) {
    for (const m of list ?? []) {
      const key = `${entry.name}.${m.name}`
      m.docs = words.members[key] ?? sentence(spelled(astra(m.docs)))
      if (words.signatures[key]) m.call = words.signatures[key]
    }
  }
}
for (const c of classes) describe(c, words.classes[c.name])
for (const c of components) describe(c)
for (const t of types) describe(t, words.types[t.name])
for (const l of libraries) describe(l, words.types[l.name])
for (const f of functions) f.docs ??= words.members[f.name]

export const version = /^version = "([^"]+)"/m.exec(read('Cargo.toml'))[1]
export { components, types, libraries, functions }
export const enums = surface.enums.map((each) => ({ ...each, docs: words.enums[each.name] }))
export const recipes = exported.recipes.map((recipe) => ({ ...recipe, summary: sentence(spelled(recipe.summary)) }))
export const settings = exported.settings.map((setting) => ({ ...setting, docs: spelled(setting.docs) }))
export const descriptions = words
export const groups = json('docs/reference/groups.json')

export const handle = members([...dataTypes.values()].find((raw) => raw.name === 'Corner').members)
  .filter((m) => HANDLE.has(m.name)).map((m) => ({ ...m, docs: words.members[`Component handle.${m.name}`] }))

export function icon(name) {
  const path = `engine/assets/icons/${name}.svg`
  return name && existsSync(join(repo, path)) ? read(path).trim() : undefined
}
