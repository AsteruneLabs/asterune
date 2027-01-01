export interface SymbolEntry { n: string; o?: string; k: string; u: string; d?: string }
export interface PassageEntry { t: string; p: string; u: string; x: string }
export interface SearchIndex { symbols: SymbolEntry[]; passages: PassageEntry[] }
export interface Result { title: string; where: string; about: string; url: string; code: boolean; score: number }

const initials = (name: string) => name.replace(/[^A-Z]/g, '').toLowerCase()

function fit(name: string, word: string) {
  const lower = name.toLowerCase()
  if (lower === word) return 100
  if (lower.startsWith(word)) return 80 - Math.min(20, lower.length - word.length)
  const inside = lower.indexOf(word)
  if (inside > 0 && /[A-Z]/.test(name[inside]!)) return 52 - Math.min(12, lower.length - word.length)
  if (word.length > 1 && initials(name).startsWith(word)) return 45
  return inside > 0 && word.length > 2 ? 30 : 0
}

const KIND: Record<string, number> = { Class: 9, Component: 9, Library: 7, Type: 6, Enum: 5, Function: 6, Setting: 1 }

export function search(index: SearchIndex, query: string, count = 24): Result[] {
  const words = query.toLowerCase().trim().split(/[\s.:#()]+/).filter(Boolean)
  if (!words.length) return []
  const found: Result[] = []
  for (const entry of index.symbols) {
    const last = words[words.length - 1]!
    let score = 0
    if (words.length === 1) score = fit(entry.n, last)
    else if (entry.o) {
      const name = fit(entry.n, last)
      const before = words.slice(0, -1).filter((word, at) => at > 0 || word !== 'enum' || words.length === 2).join('')
      const owner = fit(entry.o.replace(/^Enum\./, ''), before)
      if (name && owner) score = name * 0.6 + owner * 0.5
      else score = fit(entry.n, words.join('')) * 0.95
    } else score = fit(entry.n, words.join('')) * 0.95
    if (!score) continue
    score += KIND[entry.k] ?? 0
    found.push({ title: entry.o ? `${entry.o}.${entry.n}` : entry.n, where: entry.k, about: entry.d ?? '', url: entry.u, code: true, score })
  }
  for (const entry of index.passages) {
    const title = entry.t.toLowerCase()
    const body = entry.x.toLowerCase()
    const page = entry.p.toLowerCase()
    let score = 0
    for (const word of words) {
      const start = new RegExp(`(^|[^a-z0-9])${word.replace(/[.*+?^${}()|[\]\\]/g, '\\$&')}`)
      const here = start.test(title) ? 46 : start.test(page) ? 24 : start.test(body) ? 14 : body.includes(word) ? 5 : 0
      if (!here) { score = 0; break }
      score += here / words.length
    }
    if (!score) continue
    if (title === words.join(' ')) score += 45
    else if (body.includes(words.join(' ')) && words.length > 1) score += 10
    if (entry.t === entry.p) score += 6
    found.push({ title: entry.t, where: entry.t === entry.p ? 'Guide' : entry.p, about: snippet(entry.x, words), url: entry.u, code: false, score })
  }
  return found.sort((a, b) => b.score - a.score || a.title.length - b.title.length).slice(0, count)
}

function snippet(body: string, words: string[]) {
  const lower = body.toLowerCase()
  const at = Math.min(...words.map((word) => lower.indexOf(word)).filter((each) => each >= 0))
  if (!Number.isFinite(at) || at < 70) return body.slice(0, 180)
  const from = body.lastIndexOf(' ', at - 50) + 1
  return `… ${body.slice(from, from + 180)}`
}
