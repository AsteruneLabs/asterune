import type { APIRoute } from 'astro'
import { classes, components, enums, functions, kinds, libraries, settings, types, type Member } from '../lib/api'
import { allGuides, passages } from '../lib/guide'
import type { PassageEntry, SymbolEntry } from '../lib/search-rank'

const KIND = { property: 'Property', method: 'Method', event: 'Event', function: 'Function', constant: 'Constant' }

export const GET: APIRoute = async () => {
  const symbols: SymbolEntry[] = []
  for (const kind of kinds) for (const entry of kind.entries) symbols.push({ n: entry.name, k: kind.one, u: `/reference/${kind.id}/${entry.name}/`, d: entry.docs })
  const members = (owner: string, folder: string, list: Member[], field?: string) => {
    for (const m of list) symbols.push({ n: m.name, o: owner, k: m.kind === 'property' && field ? field : KIND[m.kind], u: `/reference/${folder}/${owner}/#${m.name}`, d: m.docs })
  }
  for (const c of classes) members(c.name, 'classes', [...c.members, ...(c.statics ?? [])])
  for (const c of components) members(c.name, 'components', c.members, 'Field')
  for (const t of types) members(t.name, 'types', [...t.constructors, ...t.members])
  for (const l of libraries) members(l.name, 'libraries', l.members)
  for (const e of enums) for (const item of e.items) symbols.push({ n: item.name, o: `Enum.${e.name}`, k: 'Enum item', u: `/reference/enums/${e.name}/#${item.name}` })
  for (const f of functions) symbols.push({ n: f.name, k: 'Function', u: `/reference/globals/#${f.name}`, d: f.docs })
  for (const s of settings) symbols.push({ n: s.name, o: s.category, k: 'Setting', u: `/reference/settings/#${s.category}.${s.name}`, d: s.docs })

  const text: PassageEntry[] = (await allGuides()).flatMap((guide) => passages(guide).filter((part) => part.title || part.text).map((part) => ({
    t: part.title ?? guide.title, p: guide.title, u: `/${guide.section.id}/${guide.slug}/${part.slug ? `#${part.slug}` : ''}`, x: part.text,
  })))
  return new Response(JSON.stringify({ symbols, passages: text }), { headers: { 'Content-Type': 'application/json' } })
}
