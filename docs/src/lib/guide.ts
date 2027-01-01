import { readFileSync } from 'node:fs'
import { getCollection, type CollectionEntry } from 'astro:content'
import { escape, functionUrl, urlOf } from './api'
import { address, addresses } from './links'
import { nav } from './nav'
import { sections, type Section } from './site'

export interface Heading { depth: number; slug: string; text: string }
export interface Guide { section: Section; slug: string; title: string; about: string; source: string; html: string; headings: Heading[]; experimental: boolean }

const COMPONENTS = 'reference-built-in-components'
const LANGUAGES: Record<string, string> = {
  luau: 'Astra', lua: 'Astra', astra: 'Astra', rust: 'Rust', sh: 'Shell', json: 'JSON', toml: 'TOML', wgsl: 'WGSL', html: 'HTML', diff: 'Diff',
}

const text = (html: string) => html.replace(/<[^>]+>/g, '').replace(/&lt;/g, '<').replace(/&gt;/g, '>').replace(/&quot;/g, '"').replace(/&#39;|&#x27;/g, "'").replace(/&amp;/g, '&')

function linkCode(html: string) {
  const seen = new Set<string>()
  let skip = 0
  return html.split(/(<[^>]+>)/).map((part, at, parts) => {
    if (/^<(a|pre|h[1-6])\b/.test(part)) skip++
    else if (/^<\/(a|pre|h[1-6])>/.test(part)) skip--
    else if (!skip && at % 2 === 0 && parts[at - 1] === '<code>' && parts[at + 1] === '</code>') {
      const code = text(part)
      const to = urlOf(code) ?? functionUrl(code)
      if (to && !seen.has(to)) { seen.add(to); return `<a href="${to}">${part}</a>` }
    }
    return part
  }).join('')
}

function finish(raw: string, section: Section, slug: string) {
  const here = `/${section.id}/${slug}/`
  let html = raw.replace(/<h1\b[^>]*>[\s\S]*?<\/h1>\s*/, '')
  const cut = html.search(new RegExp(`<h2[^>]*id="${COMPONENTS}"`))
  if (cut >= 0) html = `${html.slice(0, cut)}<h2 id="built-in-components">Built-in components</h2><p>See the <a href="/reference/components/">component reference</a> for all built-in components, including their fields, ranges, and events.</p>`
  html = html.replace(/(<a\b[^>]*?href=")([^"]+)"/g, (_, before: string, target: string) => {
    const to = address(target.replace(/^#/, `${slug}.md#`).replace(/&amp;/g, '&'), section.folder)
    return `${before}${escape(to.startsWith(`${here}#`) ? to.slice(here.length) : to)}"`
  })
  html = linkCode(html)
  const headings: Heading[] = []
  html = html.replace(/<h([2-4])([^>]*)id="([^"]+)"([^>]*)>([\s\S]*?)<\/h\1>/g, (_, depth: string, a: string, slug: string, b: string, inner: string) => {
    headings.push({ depth: Number(depth), slug, text: text(inner) })
    return `<h${depth}${a}id="${slug}"${b}>${inner}<a class="anchor" href="#${slug}" aria-label="Link to ${escape(text(inner))}">#</a></h${depth}>`
  })
  html = html.replace(/<table>/g, '<div class="table" tabindex="0"><table>').replace(/<\/table>/g, '</table></div>')
  html = html.replace(/<pre\b([^>]*)>([\s\S]*?)<\/pre>/g, (pre, attributes: string) => {
    const language = /data-language="([^"]+)"/.exec(attributes)?.[1] ?? ''
    return `<div class="code-block"><div class="code-bar"><span>${LANGUAGES[language] ?? ''}</span><button type="button" data-copy>Copy</button></div>${pre}</div>`
  })
  return { html, headings }
}

async function load(section: Section): Promise<Guide[]> {
  const entries = (await getCollection(section.folder)) as CollectionEntry<'guides'>[]
  const byId = new Map(entries.map((entry) => [entry.id, entry]))
  return nav[section.id].flatMap((group) => group.pages.map((page) => {
    const entry = byId.get(page.slug)
    if (!entry?.rendered) throw new Error(`docs/${section.folder}/${page.slug}.md was not rendered`)
    const title = /^# (.+)$/m.exec(entry.body ?? '')?.[1]?.replaceAll('`', '') ?? page.title
    return { section, slug: page.slug, title, about: page.about, experimental: page.experimental, source: `docs/${section.folder}/${page.slug}.md`, ...finish(entry.rendered.html, section, page.slug) }
  }))
}

let guides: Promise<Guide[]> | undefined
export const allGuides = () => (guides ??= Promise.all(sections.map(load)).then((lists) => lists.flat()))

export const markdown = (guide: Guide, site: URL) => addresses(readFileSync(guide.source.slice(5), 'utf8'), guide.section.folder)
  .replace(/\]\((\/[^)]*)\)/g, (_, path: string) => `](${new URL(path, site).href})`)

export function passages(guide: Guide) {
  const parts = guide.html.replace(/<a class="anchor"[\s\S]*?<\/a>|<div class="code-bar">[\s\S]*?<\/div>/g, '').split(/(?=<h[2-4]\b)/)
  return parts.map((part) => {
    const heading = /^<h[2-4][^>]*id="([^"]+)"[^>]*>([\s\S]*?)<\/h[2-4]>/.exec(part)
    return { slug: heading?.[1], title: heading ? text(heading[2]!) : undefined, text: text((heading ? part.slice(heading[0].length) : part).replace(/<\/(p|li|td|th|pre|tr)>|<br>/g, ' ')).replace(/\s+/g, ' ').trim() }
  })
}

const INTERFACE = ['ui', 'composition', 'ui-shaders', 'core-ui', 'accessibility', 'video']

export async function guidesOn(name: string, family?: string, count = 4) {
  const inCode = new RegExp(`<code>(?:Enum\\.)?${name}(?:[.:(][^<]*)?</code>`, 'g')
  return (await allGuides()).filter((guide) => guide.section.id === 'guides' && guide.slug !== 'studio-mcp' && (family !== 'Interface' || INTERFACE.includes(guide.slug)))
    .map((guide) => ({ guide, score: [...guide.html.matchAll(inCode)].length + (guide.headings.some((heading) => new RegExp(`\\b${name}s?\\b`).test(heading.text)) ? 4 : 0) }))
    .filter((each) => each.score > (family === 'Interface' ? 0 : 2)).sort((a, b) => b.score - a.score).slice(0, count).map((each) => each.guide)
}
