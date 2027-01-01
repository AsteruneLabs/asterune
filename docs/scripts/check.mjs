import { existsSync, readdirSync, readFileSync } from 'node:fs'
import { join } from 'node:path'
import { classes, components, descriptions, enums, groups, functions, handle, libraries, types } from './model.mjs'

const problems = []

const members = new Set([...functions.map((f) => f.name), ...handle.map((m) => `Component handle.${m.name}`)])
for (const entry of [...classes, ...components, ...types, ...libraries]) {
  for (const m of [...entry.members, ...(entry.statics ?? []), ...(entry.constructors ?? [])]) members.add(`${entry.name}.${m.name}`)
}
const known = {
  classes: new Set(classes.map((c) => c.name)),
  enums: new Set(enums.map((e) => e.name)),
  types: new Set([...types, ...libraries].map((t) => t.name)),
  members,
  signatures: members,
}
for (const [file, entries] of Object.entries(descriptions)) {
  for (const key of Object.keys(entries)) if (!known[file].has(key)) problems.push(`docs/reference/${file}.json references unknown symbol: ${key}`)
}

for (const [kind, lists] of Object.entries(groups)) {
  const names = Object.values(lists).flat()
  const real = new Set({ classes, types, enums, libraries }[kind].map((each) => each.name))
  for (const name of names) if (!real.has(name)) problems.push(`docs/reference/groups.json references unknown symbol: ${name}`)
  for (const name of new Set(names.filter((each, at) => names.indexOf(each) !== at))) problems.push(`docs/reference/groups.json lists duplicate symbol: ${name}`)
}

if (!existsSync('dist')) problems.push('missing dist/ directory: run `pnpm build` first')
else {
  const pages = new Map()
  for (const path of readdirSync('dist', { recursive: true })) {
    if (!path.endsWith('.html')) continue
    const html = readFileSync(join('dist', path), 'utf8').replace(/<script\b[\s\S]*?<\/script>/g, '')
    const address = `/${path.replaceAll('\\', '/').replace(/index\.html$/, '')}`
    const ids = [...html.matchAll(/\sid="([^"]+)"/g)].map(([, id]) => id)
    for (const id of new Set(ids.filter((id, at) => ids.indexOf(id) !== at))) problems.push(`${address} has duplicate id "${id}"`)
    pages.set(address, { ids: new Set(ids), links: new Set([...html.matchAll(/<a\b[^>]*?\shref="([^"]+)"/g)].map(([, href]) => href)) })
  }
  const reach = (from, href) => {
    const [path, anchor] = href.split('#')
    const to = path || from
    const page = pages.get(to)
    if (!page) return existsSync(join('dist', to)) && !to.endsWith('/') ? undefined : 'page not found'
    return anchor && !page.ids.has(decodeURIComponent(anchor)) ? 'missing anchor' : undefined
  }
  const broken = new Map()
  for (const [from, { links }] of pages) {
    for (const href of links) {
      if (!/^[/#]/.test(href)) { if (!/^(https?|mailto):/.test(href)) broken.set(href, [from, 'invalid URL scheme']); continue }
      const why = reach(from, href)
      if (why) broken.set(href.startsWith('#') ? from + href : href, [from, why])
    }
  }
  for (const entry of JSON.parse(readFileSync('dist/search.json', 'utf8')).symbols) {
    const why = reach('/', entry.u)
    if (why) broken.set(entry.u, ['search', why])
  }
  for (const [href, [from, why]] of broken) problems.push(`${from} links to ${href}: ${why}`)
  console.log(`Checked ${pages.size} pages.`)
}

if (problems.length) {
  console.error(problems.join('\n'))
  process.exit(1)
}
console.log('All checks passed.')
