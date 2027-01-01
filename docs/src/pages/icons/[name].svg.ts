import type { APIRoute, GetStaticPaths } from 'astro'
import { iconNames } from '../../lib/icons'
import { icon } from '../../lib/api'

export const getStaticPaths = (() => iconNames.map((path) => ({ params: { name: path.split('/').pop()! }, props: { path } }))) satisfies GetStaticPaths
export const GET: APIRoute<{ path: string }> = ({ props }) => new Response(icon(props.path), { headers: { 'Content-Type': 'image/svg+xml' } })
