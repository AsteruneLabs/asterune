import { posix } from 'node:path'
import { components } from './api'
import { repo, sections } from './site'

const component = new Map(components.map((c) => [c.name.toLowerCase(), c.name]))

export function address(target: string, folder: string) {
  if (/^([a-z]+:|#|\/)/.test(target)) return target
  const [path, anchor] = target.split('#') as [string, string?]
  const file = posix.join('docs', folder, path)
  const [root, inside, name, ...more] = file.split('/')
  const section = sections.find((each) => each.folder === inside)
  if (root !== 'docs' || !section || !name?.endsWith('.md') || more.length) return `${repo}/${/\.\w+$/.test(file) ? 'blob' : 'tree'}/main/${file}${anchor ? `#${anchor}` : ''}`
  const slug = name.slice(0, -3)
  if (slug === 'composition' && anchor) {
    if (component.has(anchor)) return `/reference/components/${component.get(anchor)}/`
    if (anchor === 'reference-built-in-components') return '/reference/components/'
  }
  return `/${section.id}/${slug === 'README' ? '' : `${slug}/`}${anchor ? `#${anchor}` : ''}`
}

export const addresses = (text: string, folder: string) => text.split(/(^ *```[\s\S]*?^ *```)/m)
  .map((part, at) => (at % 2 ? part : part.replace(/\]\(([^)\s]+)\)/g, (_, target: string) => `](${address(target, folder)})`))).join('')
