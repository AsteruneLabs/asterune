document.addEventListener('click', async (event) => {
  const button = (event.target as Element).closest<HTMLButtonElement>('[data-copy]')
  if (!button) return
  const code = button.closest('.code-block')?.querySelector('pre')?.textContent ?? ''
  try {
    await navigator.clipboard.writeText(code.replace(/\n$/, ''))
    button.textContent = 'Copied'
  } catch {
    button.textContent = 'Failed to copy'
  }
  setTimeout(() => { button.textContent = 'Copy' }, 1600)
})

const root = document.documentElement
document.querySelector('[data-theme-toggle]')?.addEventListener('click', () => {
  const dark = root.dataset.theme ? root.dataset.theme === 'dark' : !matchMedia('(prefers-color-scheme: light)').matches
  root.dataset.theme = dark ? 'light' : 'dark'
  try { localStorage.setItem('theme', root.dataset.theme) } catch {}
})

const sidebar = document.querySelector<HTMLElement>('.sidebar')
const menu = document.querySelector<HTMLButtonElement>('[data-menu]')
if (sidebar && menu) {
  const open = (on: boolean) => {
    sidebar.classList.toggle('open', on)
    menu.setAttribute('aria-expanded', String(on))
  }
  menu.addEventListener('click', () => open(!sidebar.classList.contains('open')))
  document.addEventListener('keydown', (event) => {
    if (event.key === 'Escape' && sidebar.classList.contains('open')) { open(false); menu.focus() }
  })
  sidebar.addEventListener('click', (event) => { if ((event.target as Element).closest('a')) open(false) })
  const current = sidebar.querySelector<HTMLElement>('[aria-current="page"]')
  if (current && current.offsetTop + current.offsetHeight > sidebar.clientHeight) sidebar.scrollTop = Math.max(0, current.offsetTop - sidebar.clientHeight / 3)
}

const links = [...document.querySelectorAll<HTMLAnchorElement>('.toc a')]
const targets = links.map((link) => document.getElementById(decodeURIComponent(link.hash.slice(1))))
if (links.length) {
  let waiting = false
  const mark = () => {
    waiting = false
    const line = 110
    let at = targets.findLastIndex((target) => target && target.getBoundingClientRect().top <= line)
    if (innerHeight + scrollY >= root.scrollHeight - 2) at = Math.max(at, targets.findLastIndex((target) => target && target.getBoundingClientRect().top < innerHeight))
    links.forEach((link, index) => link.toggleAttribute('data-at', index === at))
    const toc = links[0]!.closest<HTMLElement>('.toc')!
    const link = links[at]
    if (link && (link.offsetTop < toc.scrollTop || link.offsetTop + link.offsetHeight > toc.scrollTop + toc.clientHeight)) toc.scrollTop = link.offsetTop - toc.clientHeight / 2
  }
  addEventListener('scroll', () => { if (!waiting) { waiting = true; requestAnimationFrame(mark) } }, { passive: true })
  mark()
}
