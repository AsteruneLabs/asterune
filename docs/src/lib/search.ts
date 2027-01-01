import { search, type SearchIndex } from './search-rank'

const dialog = document.querySelector<HTMLDialogElement>('#search')!
const input = dialog.querySelector('input')!
const list = dialog.querySelector('ul')!
const status = dialog.querySelector('.status')!
let index: Promise<SearchIndex> | undefined
let chosen = 0

const load = () => (index ??= fetch('/search.json').then((answer) => {
  if (!answer.ok) throw new Error(String(answer.status))
  return answer.json() as Promise<SearchIndex>
}).catch((error) => { index = undefined; throw error }))

const escape = (text: string) => text.replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/"/g, '&quot;')
function marked(text: string, words: string[]) {
  if (!words.length) return escape(text)
  const any = new RegExp(`(${words.map((word) => word.replace(/[.*+?^${}()|[\]\\]/g, '\\$&')).join('|')})`, 'gi')
  return text.split(any).map((part, at) => (at % 2 ? `<mark>${escape(part)}</mark>` : escape(part))).join('')
}

function choose(at: number) {
  const items = [...list.children]
  if (!items.length) { input.removeAttribute('aria-activedescendant'); return }
  chosen = (at + items.length) % items.length
  items.forEach((item, each) => item.setAttribute('aria-selected', String(each === chosen)))
  items[chosen]!.scrollIntoView({ block: 'nearest' })
  input.setAttribute('aria-activedescendant', items[chosen]!.id)
}

async function show() {
  const query = input.value
  if (!query.trim()) { list.replaceChildren(); status.textContent = ''; return }
  let found
  try { found = search(await load(), query) } catch { status.textContent = 'Failed to load search index. Check your connection and try again.'; return }
  if (query !== input.value) return
  const words = query.trim().split(/[\s.:#()]+/).filter(Boolean)
  list.innerHTML = found.map((result, at) => `<li id="result-${at}" role="option"><a href="${escape(result.url)}" tabindex="-1"><span class="title${result.code ? ' code' : ''}">${marked(result.title, words)}</span><span class="where">${escape(result.where)}</span>${result.about ? `<span class="about">${marked(result.about.replaceAll('`', ''), result.code ? [] : words)}</span>` : ''}</a></li>`).join('')
  list.scrollTop = 0
  status.textContent = found.length ? '' : `No results for "${query.trim()}".`
  choose(0)
}

function open() {
  if (dialog.open) return
  dialog.showModal()
  input.select()
  load().catch(() => {})
}

input.addEventListener('input', show)
input.addEventListener('keydown', (event) => {
  if (event.key === 'ArrowDown') choose(chosen + 1)
  else if (event.key === 'ArrowUp') choose(chosen - 1)
  else if (event.key === 'Enter' && !event.isComposing) list.children[chosen]?.querySelector('a')?.click()
  else return
  event.preventDefault()
})
list.addEventListener('pointermove', (event) => {
  const item = (event.target as Element).closest('li')
  if (item && item.getAttribute('aria-selected') !== 'true') choose([...list.children].indexOf(item))
})
list.addEventListener('click', (event) => { if ((event.target as Element).closest('a')) dialog.close() })
dialog.addEventListener('click', (event) => { if (event.target === dialog || (event.target as Element).closest('[data-close]')) dialog.close() })

const apple = /Mac|iPhone|iPad/.test(navigator.platform)
document.querySelectorAll('[data-key]').forEach((key) => { key.textContent = apple ? '⌘ K' : 'Ctrl K' })
document.querySelectorAll('[data-search]').forEach((button) => button.addEventListener('click', open))
document.addEventListener('keydown', (event) => {
  const typing = (event.target as Element).closest('input, textarea, [contenteditable]')
  if ((event.key.toLowerCase() === 'k' && (event.metaKey || event.ctrlKey)) || (event.key === '/' && !typing)) { event.preventDefault(); open() }
})
