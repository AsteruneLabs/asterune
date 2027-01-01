import * as model from '../../scripts/model.mjs'

export interface Member {
  name: string
  kind: 'property' | 'method' | 'event' | 'function' | 'constant'
  type?: string
  call?: string
  docs?: string
  default?: string
  readOnly?: boolean
  deprecated?: boolean
  security?: string
  parallel?: boolean
  replicated?: boolean
  saved?: boolean
  yields?: boolean
  rust?: string
  range?: (number | null)[]
  unit?: string
}
interface Entry { name: string; docs?: string; members: Member[] }
interface Rule { rule: string; classes: string[] }
export interface ClassEntry extends Entry {
  superclass?: string
  creatable: boolean
  service: boolean
  abstract?: boolean
  statics?: Member[]
  defaults: { name: string; default: string }[]
  family?: string
  parents?: Rule
  children?: Rule
  home?: string | null
  homeRequired?: boolean
  icon?: string
  tint?: string
}
export interface ComponentEntry extends Entry {
  category: string
  icon: string
  tint: string
  hosts: string[]
  needs: string[]
  implies: string[]
  conflicts: string[]
}
export interface TypeEntry extends Entry { constructors: Member[]; operators: string[]; type?: string; call?: string }
export interface EnumEntry { name: string; docs?: string; items: { name: string; value: number }[] }
export interface Recipe { name: string; astra: string; summary: string; group: string; icon: string }
export interface Setting { category: string; name: string; type: string; range: (number | null)[] | null; default: unknown; docs: string; player: boolean; live: boolean }

export const version: string = model.version
export const classes: ClassEntry[] = model.classes
export const components: ComponentEntry[] = model.components
export const types: TypeEntry[] = model.types
export const libraries: Entry[] = model.libraries
export const functions: Member[] = model.functions
export const enums: EnumEntry[] = model.enums
export const recipes: Recipe[] = model.recipes
export const settings: Setting[] = model.settings
export const handle: Member[] = model.handle
export const icon: (name?: string) => string | undefined = model.icon

export const kinds = [
  { id: 'classes', label: 'Classes', one: 'Class', about: 'Instance classes and engine services.', entries: classes },
  { id: 'components', label: 'Components', one: 'Component', about: 'Built-in components for Objects, UI elements, Environments, and Cameras.', entries: components },
  { id: 'types', label: 'Types', one: 'Type', about: 'Value types, structs, and options tables used by the API.', entries: types },
  { id: 'enums', label: 'Enums', one: 'Enum', about: 'Enumerated values such as materials, key codes, and alignment modes.', entries: enums },
  { id: 'libraries', label: 'Libraries', one: 'Library', about: 'Standard and engine modules for math, strings, tables, entities, and tasks.', entries: libraries },
] as const
export type Kind = (typeof kinds)[number]

const urls = new Map<string, string>()
for (const kind of [...kinds].reverse()) {
  if (kind.id !== 'enums') for (const entry of kind.entries) urls.set(entry.name, `/reference/${kind.id}/${entry.name}/`)
}
const enumUrls = new Map(enums.map((each) => [each.name, each]))
const membersOf = new Map<string, Set<string>>()
for (const kind of [...kinds].reverse()) {
  if (kind.id === 'enums') continue
  for (const entry of kind.entries) {
    const more = entry as Partial<ClassEntry & TypeEntry>
    membersOf.set(entry.name, new Set([...entry.members, ...(more.statics ?? []), ...(more.constructors ?? [])].map((m) => m.name)))
  }
}
const classOf = new Map(classes.map((c) => [c.name, c]))
const bare = new Set(functions.map((f) => f.name))

export function ancestry(name: string) {
  const line: ClassEntry[] = []
  for (let at = classOf.get(name); at; at = classOf.get(at.superclass ?? '')) line.push(at)
  return line
}

export function urlOf(code: string): string | undefined {
  const picked = /^Enum\.(\w+)(?:\.(\w+))?$/.exec(code)
  if (picked) {
    const found = enumUrls.get(picked[1]!)
    return found && `/reference/enums/${found.name}/${found.items.some((item) => item.name === picked[2]) ? `#${picked[2]}` : ''}`
  }
  const [, owner, member] = /^(\w+)(?:[.:](\w+))?(?:\(.*\))?$/.exec(code) ?? []
  if (!owner) return undefined
  if (!member) return /^[A-Z]/.test(owner) ? urls.get(owner) : undefined
  if (membersOf.get(owner)?.has(member)) return `${urls.get(owner)}#${member}`
  const above = ancestry(owner).find((c) => membersOf.get(c.name)?.has(member))
  return above && `${urls.get(above.name)}#${member}`
}
export const typeUrl = (name: string) => urls.get(name)
export const functionUrl = (name: string) => (bare.has(name) ? `/reference/globals/#${name}` : undefined)

export const escape = (text: string) => text.replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;').replace(/"/g, '&quot;')

const PRIMITIVES = /^(any|unknown|nil|number|string|boolean|table|function|buffer|thread|userdata|vector|true|false)$/

export function typeHtml(text: string) {
  return text.replace(/Enum\.\w+|[A-Za-z_]\w*(?=\??\s*:(?!:))|[A-Za-z_]\w*|"[^"]*"|->|[&<>]/g, (token, at: number) => {
    if (token.startsWith('"')) return `<span class="s">${escape(token)}</span>`
    if (/^\W/.test(token)) return escape(token)
    if (/^\??\s*:(?!:)/.test(text.slice(at + token.length))) return `<span class="p">${token}</span>`
    if (token.startsWith('Enum.')) { const to = urlOf(token); return to ? `<a href="${to}">${token}</a>` : token }
    const to = urls.get(token)
    if (to && !PRIMITIVES.test(token)) return `<a href="${to}">${token}</a>`
    return `<span class="t">${token}</span>`
  })
}

function overloads(type: string) {
  const parts: string[] = []
  let depth = 0
  let from = 0
  for (let at = 0; at < type.length; at++) {
    const c = type[at]!
    if ('({[<'.includes(c)) depth++
    else if (')}]'.includes(c) || (c === '>' && type[at - 1] !== '-')) depth--
    else if (c === '&' && depth === 0) { parts.push(type.slice(from, at)); from = at + 1 }
  }
  parts.push(type.slice(from))
  return parts.map((part) => {
    const inner = part.trim().replace(/^\((\(.*)\)$/s, '$1')
    return inner.startsWith('(') && inner.includes('->') ? inner.replace(/^(\(.*?\)) -> /s, '$1: ') : undefined
  })
}

export const callable = (member: Member) => Boolean(member.call) || /^\(\(/.test(member.type ?? '')

export function signatures(member: Member, owner?: string) {
  const separator = member.kind === 'method' ? ':' : '.'
  const before = owner ? `<span class="o">${owner}${separator}</span>` : ''
  const name = `${before}<b>${escape(member.name)}</b>`
  if (member.call) return [`${name}${typeHtml(member.call)}`]
  const ways = callable(member) ? overloads(member.type ?? '') : []
  if (ways.length && ways.every(Boolean)) return ways.map((way) => `${name}${typeHtml(way!)}`)
  return [`${name}${member.type ? `: ${typeHtml(member.type)}` : ''}`]
}

export function prose(text?: string) {
  return (text ?? '').split(/(`[^`]+`)/).map((part) => {
    if (!part.startsWith('`')) return escape(part)
    const code = part.slice(1, -1)
    const to = urlOf(code) ?? functionUrl(code)
    return to ? `<a class="code" href="${to}"><code>${escape(code)}</code></a>` : `<code>${escape(code)}</code>`
  }).join('')
}

export function grouped<T>(list: readonly T[], key: (item: T) => string) {
  const groups = new Map<string, T[]>()
  for (const item of list) groups.set(key(item), [...(groups.get(key(item)) ?? []), item])
  return [...groups].map(([label, items]) => ({ label, items }))
}

const SPELLED: Record<string, string> = { PostEffect: 'Post effects', Values: 'Other' }
export function groupsOf(kind: Kind): { label: string; items: { name: string; docs?: string }[] }[] {
  const chosen = Object.entries((model.groups as Record<string, Record<string, string[]>>)[kind.id] ?? {})
  const order = chosen.map(([label]) => label)
  const label = (entry: { name: string; family?: string; category?: string }) => {
    const family = entry.family ?? entry.category ?? 'Other'
    return chosen.find(([, names]) => names.includes(entry.name))?.[0] ?? SPELLED[family] ?? family
  }
  const found = grouped<{ name: string; docs?: string }>(kind.entries, label)
  const fixed = kind.id !== 'classes'
  return found.sort((a, b) => Number(a.label === 'Other') - Number(b.label === 'Other')
    || (fixed ? order.indexOf(a.label) - order.indexOf(b.label) : 0) || a.label.localeCompare(b.label))
}
export const slug = (label: string) => label.toLowerCase().replace(/\W+/g, '-')
