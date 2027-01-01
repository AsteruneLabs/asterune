import { execFileSync } from 'node:child_process'
import { readFileSync, writeFileSync } from 'node:fs'

const file = 'src/data/engine.json'
const printed = execFileSync('cargo', ['run', '--quiet', '--locked', '-p', 'asterune-runtime', '--example', 'docs_reference'], { cwd: '..', encoding: 'utf8', maxBuffer: 1 << 28, stdio: ['ignore', 'pipe', 'inherit'] })

if (!process.argv.includes('--check')) writeFileSync(file, printed)
else if (readFileSync(file, 'utf8') !== printed) {
  console.error(`docs/${file} is out of date; run \`pnpm sync\` in docs/`)
  process.exit(1)
}
