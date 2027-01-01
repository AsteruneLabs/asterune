import type { APIRoute, GetStaticPaths } from 'astro'
import { allGuides, markdown, type Guide } from '../../lib/guide'

export const getStaticPaths = (async () => (await allGuides()).map((guide) => ({
  params: { section: guide.section.id, slug: guide.slug }, props: { guide },
}))) satisfies GetStaticPaths

export const GET: APIRoute<{ guide: Guide }> = ({ props, site }) => new Response(markdown(props.guide, site!), { headers: { 'Content-Type': 'text/markdown; charset=utf-8' } })
