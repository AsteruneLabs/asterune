import type { APIRoute } from 'astro'
import { kinds, version } from '../lib/api'
import { plain } from '../lib/inline'
import { nav } from '../lib/nav'
import { sections } from '../lib/site'

export const GET: APIRoute = ({ site }) => {
  const to = (path: string) => new URL(path, site).href
  const lines = ['# Asterune', '', `> Asterune is an open-source 3D game engine with a visual editor, Asterune Studio. Games are written in Astra (a typed dialect of Luau) or Rust. This documentation covers version ${version}.`]
  for (const section of sections) {
    lines.push('', `## ${section.title}`, '')
    for (const page of nav[section.id].flatMap((group) => group.pages)) lines.push(`- [${page.title}](${to(`/${section.id}/${page.slug}.md`)}): ${plain(page.about)}`)
  }
  lines.push('', '## API reference', '')
  for (const kind of kinds) lines.push(`- [${kind.label}](${to(`/reference/${kind.id}/`)}): ${kind.about}`)
  return new Response(`${lines.join('\n')}\n`, { headers: { 'Content-Type': 'text/plain; charset=utf-8' } })
}
