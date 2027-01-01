import { defineConfig } from 'astro/config'
import sitemap from '@astrojs/sitemap'
import { codeThemes } from './src/lib/code-theme.ts'

export default defineConfig({
  site: 'https://docs.asterune.com',
  trailingSlash: 'always',
  prefetch: { prefetchAll: false, defaultStrategy: 'hover' },
  markdown: { shikiConfig: { themes: codeThemes, defaultColor: false, langAlias: { astra: 'luau' } } },
  integrations: [sitemap()],
})
