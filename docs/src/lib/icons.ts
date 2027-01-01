import { classes, components, icon, recipes } from './api'

const FALLBACK = 'class/cube'
export const iconNames = [...new Set([FALLBACK, ...[...classes, ...components, ...recipes].map((each) => each.icon)])].filter((name): name is string => Boolean(icon(name)))

export const iconUrl = (name?: string) => `/icons/${(name && iconNames.includes(name) ? name : FALLBACK).split('/').pop()}.svg`
