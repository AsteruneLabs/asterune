import { existsSync, readFileSync, readdirSync } from 'node:fs'
import { sections, type Section } from './site'
import { addresses } from './links'

export interface PageLink { slug: string; title: string; about: string; href: string; experimental: boolean }
export interface Group { title: string; pages: PageLink[] }

const row = /^\| \[(.+?)\]\(([\w-]+)\.md\)(.*?) \| (.+?) \|$/gm

function read(section: Section): Group[] {
  const file = `${section.folder}/README.md`
  if (!existsSync(file)) return []
  const groups = readFileSync(file, 'utf8').split(/^## /m).slice(1).map((text) => ({
    title: text.split('\n')[0]!.trim(),
    pages: [...text.matchAll(row)].map(([, title, slug, note, about]) => ({
      slug: slug!,
      title: title!.replaceAll('`', ''),
      about: addresses(about!.replaceAll('\\|', '|'), section.folder),
      href: `/${section.id}/${slug}/`,
      experimental: /experimental/.test(note!),
    })),
  })).filter((group) => group.pages.length)
  const listed = new Set(groups.flatMap((group) => group.pages.map((page) => page.slug)))
  const missing = readdirSync(section.folder).filter((name) => name.endsWith('.md') && name !== 'README.md' && !listed.has(name.slice(0, -3)))
  if (missing.length) throw new Error(`${file} does not list ${missing.join(', ')}`)
  return groups
}

export const nav = Object.fromEntries(sections.map((section) => [section.id, read(section)])) as Record<Section['id'], Group[]>
