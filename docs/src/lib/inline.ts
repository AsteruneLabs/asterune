import { escape } from './api'

export const inline = (text: string) => text.split(/(`[^`]+`)/).map((part) => (part.startsWith('`') && part.length > 1
  ? `<code>${escape(part.slice(1, -1))}</code>`
  : escape(part).replace(/\[([^\]]+)\]\(([^)]+)\)/g, '<a class="link" href="$2">$1</a>'))).join('')
export const plain = (text: string) => text.replace(/\[([^\]]+)\]\([^)]+\)/g, '$1').replaceAll('`', '')
