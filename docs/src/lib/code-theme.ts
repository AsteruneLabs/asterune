import type { ShikiConfig } from 'astro'

const scopes = {
  comment: ['comment', 'punctuation.definition.comment'],
  keyword: ['keyword', 'storage', 'keyword.control', 'keyword.other'],
  operator: ['keyword.operator', 'punctuation'],
  string: ['string', 'punctuation.definition.string'],
  number: ['constant.numeric', 'constant.language'],
  type: ['entity.name.type', 'support.type', 'storage.type.primitive', 'entity.name.type.numeric'],
  function: ['entity.name.function', 'support.function', 'meta.function-call entity.name.function'],
  property: ['support.type.property-name', 'meta.object-literal.key', 'entity.name.tag', 'entity.other.attribute-name'],
  self: ['variable.language.self'],
  plain: ['variable', 'variable.other', 'meta.attribute'],
}

function theme(name: string, type: 'dark' | 'light', background: string, colors: Record<keyof typeof scopes, string>) {
  return {
    name, type,
    colors: { 'editor.background': background, 'editor.foreground': colors.plain },
    settings: [
      { settings: { background, foreground: colors.plain } },
      ...Object.entries(scopes).map(([key, scope]) => ({ scope, settings: { foreground: colors[key as keyof typeof scopes] } })),
    ],
  }
}

export const codeThemes: ShikiConfig['themes'] = {
  dark: theme('asterune-ink', 'dark', '#09080f', {
    comment: '#a19cc4', keyword: '#b8b1fa', operator: '#b1acca', string: '#f2b47e', number: '#f2a160',
    type: '#9be0b0', function: '#8fd3e8', property: '#a9cce6', self: '#f08bb8', plain: '#edeaf8',
  }),
  light: theme('asterune-paper', 'light', '#efedf9', {
    comment: '#625d80', keyword: '#4b3fc4', operator: '#47435f', string: '#9c4a12', number: '#a34d10',
    type: '#236a3f', function: '#1d6a85', property: '#1f5f85', self: '#a3346a', plain: '#15122a',
  }),
}
