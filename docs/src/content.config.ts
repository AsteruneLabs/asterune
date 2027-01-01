import { defineCollection } from 'astro:content'
import { glob } from 'astro/loaders'

const pages = (folder: string) => defineCollection({ loader: glob({ pattern: ['*.md', '!README.md'], base: `./${folder}` }) })

export const collections = { start: pages('start'), guides: pages('guides'), technical: pages('technical') }
