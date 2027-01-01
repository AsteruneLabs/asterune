const OPEN = '([{<'
const CLOSE = ')]}>'

function scan(text, visit) {
  let depth = 0
  for (let at = 0; at < text.length; at++) {
    const c = text[at]
    if (c === '-' && text.startsWith('---', at)) { at = text.indexOf('\n', at); if (at < 0) break; continue }
    if (c === '"') { at = text.indexOf('"', at + 1); if (at < 0) throw new Error(`Unclosed string in: ${text.slice(0, 80)}`); continue }
    if (c === '>' && text[at - 1] === '-') continue
    if (OPEN.includes(c)) depth++
    else if (CLOSE.includes(c)) depth--
    else if (visit(c, at, depth) === false) return at
  }
  return depth
}

const balance = (text) => scan(text, () => {})
const flat = (text) => text.replace(/^\s*---.*$/gm, '').replace(/\s+/g, ' ').replace(/,\s*([}\])])/g, ' $1').trim()
const tidy = (type) => type.replace(/\bEnum_(\w+)/g, 'Enum.$1')

function split(text, separators) {
  const parts = []
  let from = 0
  scan(text, (c, at, depth) => {
    if (depth === 0 && separators.includes(c)) { parts.push(text.slice(from, at)); from = at + 1 }
  })
  parts.push(text.slice(from))
  return parts
}

function comment(lines) {
  const said = lines.filter((line) => line && !line.startsWith('@'))
  return {
    docs: said.join(' ') || undefined,
    readOnly: lines.includes('@readonly') || undefined,
    deprecated: lines.some((line) => line.startsWith('@deprecated')) || undefined,
  }
}

function field(name, type, said) {
  type = tidy(flat(type))
  let arrow = -1
  if (type.startsWith('(') || type.startsWith('<')) {
    scan(type, (c, at, depth) => { if (depth === 0 && c === '-' && type[at + 1] === '>') { arrow = at; return false } })
  }
  const params = type.slice(0, arrow).trim()
  const one = arrow > 0 && balance(params) === 0 && !split(type, '|&').slice(1).length
  if (!one) return { name, kind: /^AstScriptSignal\b/.test(type) ? 'event' : 'property', type, ...said }
  const method = /^\(self: \w+(, )?/.test(params)
  return { name, kind: method ? 'method' : 'function', call: `${params.replace(/^\(self: \w+(, )?/, '(')}: ${type.slice(arrow + 2).trim()}`, ...said }
}

function tableMembers(body) {
  const members = []
  let said = []
  let held = ''
  for (const line of body.split('\n')) {
    const words = line.trim()
    if (!held && words.startsWith('---')) { said.push(words.slice(3).trim()); continue }
    held += `${line}\n`
    if (balance(held) !== 0) continue
    for (const part of split(held, ',')) {
      const match = /^\s*(?:read\s+)?(\w+|\[[^\]]+\])\s*:\s*([\s\S]+)$/.exec(part)
      if (match) { members.push(field(match[1], match[2], comment(said))); said = [] }
    }
    if (held.trim()) said = []
    held = ''
  }
  return members
}

function classMembers(lines) {
  const members = []
  let said = []
  for (const line of lines) {
    const words = line.trim()
    if (words.startsWith('---')) { said.push(words.slice(3).trim()); continue }
    const method = /^function (\w+)\(self(?:, )?(.*)$/.exec(words)
    const plain = /^(\w+|\[\w+\]): (.+)$/.exec(words)
    if (method && !method[1].startsWith('__')) members.push({ name: method[1], kind: 'method', call: tidy(`(${method[2]}`), ...comment(said) })
    else if (plain) members.push(field(plain[1], plain[2], comment(said)))
    said = []
  }
  return members
}

export function declarations(text) {
  const found = []
  const lines = text.split('\n')
  let said = []
  for (let at = 0; at < lines.length; at++) {
    const line = lines[at]
    if (line.startsWith('---')) { said.push(line.slice(3).trim()); continue }
    const about = comment(said)
    said = []
    let match
    if ((match = /^declare function (\w+)(.*)$/.exec(line))) {
      found.push({ form: 'function', name: match[1], call: tidy(match[2]), ...about })
    } else if ((match = /^declare class (\w+)(.*)$/.exec(line))) {
      const body = []
      if (!match[2].trim().endsWith('end')) while (++at < lines.length && lines[at] !== 'end') body.push(lines[at])
      found.push({ form: 'class', name: match[1], members: classMembers(body), ...about })
    } else if ((match = /^(type|declare) (\w+)(<[^=:]*>)?\s*[=:]\s*(.*)$/.exec(line))) {
      let whole = match[4]
      while (at + 1 < lines.length && (balance(whole) > 0 || /[|&=]$/.test(whole.trim()))) whole += `\n${lines[++at]}`
      const body = /^\{([\s\S]*)\}\??$/.exec(whole.trim())
      const table = body && balance(body[1]) === 0 && !/^\s*\[/.test(body[1]) && !/^\s*\{?\s*\w+\s*\}?\s*$/.test(body[1])
      found.push({
        form: match[1] === 'type' ? 'type' : 'table', name: match[2],
        ...(table ? { members: tableMembers(body[1]) } : { type: tidy(flat(whole)) }), ...about,
      })
    }
  }
  return found
}
