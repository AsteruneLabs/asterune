export const repo = 'https://github.com/AsteruneLabs/asterune'
export const website = 'https://asterune.com'

export const sections = [
  { id: 'start', folder: 'start', label: 'Get started', title: 'Get started' },
  { id: 'guides', folder: 'guides', label: 'Guides', title: 'Guides' },
  { id: 'engine', folder: 'technical', label: 'Engine development', title: 'Engine development' },
] as const

export type Section = (typeof sections)[number]
export type SectionId = Section['id']

export const tabs = [
  { id: 'start', label: 'Get started', href: '/start/' },
  { id: 'guides', label: 'Guides', href: '/guides/' },
  { id: 'reference', label: 'API reference', href: '/reference/' },
  { id: 'engine', label: 'Engine development', href: '/engine/' },
] as const

export type Tab = (typeof tabs)[number]['id']
