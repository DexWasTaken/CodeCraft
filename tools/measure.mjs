// Measures the performance budgets in PLAN.md: node tools/measure.mjs path/to/codecraft.exe [folder]
// It makes a project of 100k lines in the folder (a temporary one by default) and plays scripts off the screen.
import { spawn, execFileSync } from 'node:child_process';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';

const exe = path.resolve(process.argv[2] ?? 'target/release/codecraft.exe');
const work = path.resolve(process.argv[3] ?? path.join(os.tmpdir(), 'codecraft-measure'));
const [project, config, log] = ['project', 'config', 'timings.txt'].map((n) => path.join(work, n));

const ts = (n, all) => `import { load${(n * 7) % all}, type Row${(n * 7) % all} } from './m${(n * 7) % all}';
import { total${(n * 13) % all} } from './m${(n * 13) % all}';

export interface Row${n} {
  id: number;
  name: string;
  parent?: Row${(n * 7) % all};
}

${Array.from({ length: 18 }, (_, i) => `/** Part ${i} of module ${n}. */
export function step${n}_${i}(row: Row${n}, factor = ${i}): number {
  const label = \`\${row.name}-\${factor}\`;
  if (label.length > ${i + 3}) {
    return row.id * factor + ${i};
  }
  return [1, 2, 3].map((x) => x * factor).reduce((a, b) => a + b, 0);
}
`).join('\n')}
export function load${n}(id: number): Row${n} {
  return { id, name: 'row ' + id };
}

export const total${n} = (rows: Row${n}[]) => rows.reduce((sum, row) => sum + step${n}_1(row), 0);
export const both${n} = () => [load${(n * 7) % all}(1), total${(n * 13) % all}([])];
`;
const py = (n, all) => `from app.m${(n * 7) % all} import Store${(n * 7) % all}


class Store${n}:
    """Keeps the rows of module ${n}."""

    def __init__(self, parent: "Store${(n * 7) % all} | None" = None) -> None:
        self.rows: dict[int, str] = {}
        self.parent = parent

${Array.from({ length: 20 }, (_, i) => `    def step_${i}(self, key: int, factor: int = ${i}) -> int:
        name = self.rows.get(key, f"row {key}")
        if len(name) > ${i + 3}:
            return key * factor
        return sum(x * factor for x in range(${i + 1}))
`).join('\n')}

def make_${n}() -> Store${n}:
    return Store${n}(Store${(n * 7) % all}())
`;

/** 100k lines in files of about 180 and 140 lines, as a Git repository. */
function makeProject() {
  if (fs.existsSync(path.join(project, '.git'))) return;
  let lines = 0;
  const write = (name, text) => {
    const file = path.join(project, name);
    fs.mkdirSync(path.dirname(file), { recursive: true });
    fs.writeFileSync(file, text);
    lines += text.split('\n').length - 1;
  };
  for (let n = 0; lines < 60_000; n++) write(`web/m${n}.ts`, ts(n, 300));
  for (let n = 0; lines < 100_000; n++) write(`app/m${n}.py`, py(n, 300));
  console.log(`made a project of ${lines} lines`);
  fs.writeFileSync(path.join(work, 'large.ts'), 'export function load(id: string) {\n  if (id) {\n    return db.get(`a ${id}`, { x: 1 });\n  }\n}\n'.repeat(10_000));
  const git = (...args) => execFileSync('git', ['-C', project, '-c', 'user.name=x', '-c', 'user.email=x@example.com', ...args], { stdio: 'ignore' });
  git('init');
  git('add', '.');
  git('commit', '-m', 'all');
}

const info = (pid) => JSON.parse(execFileSync('powershell', ['-NoProfile', '-Command', `Get-Process -Id ${pid} | Select-Object PrivateMemorySize64, WorkingSet64 | ConvertTo-Json`]));

/** Play a script and give back what was timed. Memory is read just before the end. */
async function play(script, ms) {
  fs.rmSync(log, { force: true });
  const env = { ...process.env, CODECRAFT_CONFIG: config, CODECRAFT_TIMINGS: log, CODECRAFT_SCRIPT: script, CODECRAFT_ASIDE: '1', CODECRAFT_CAPTURE: path.join(work, 'shot.png'), CODECRAFT_CAPTURE_MS: String(ms) };
  const started = Date.now();
  const app = spawn(exe, [project], { env, stdio: 'ignore' });
  const ended = new Promise((done) => app.once('exit', done));
  let memory;
  if (ms > 5000) {
    await new Promise((done) => setTimeout(done, ms - 2500));
    memory = info(app.pid);
  }
  await ended;
  const lines = fs.readFileSync(log, 'utf8').trim().split('\n').map((l) => l.split(' '));
  const all = (what) => lines.filter((l) => l[1] === what).map((l) => Number(l[2]));
  return { all, memory, shown: Number(lines.find((l) => l[1] === 'shown')?.[0]) - started };
}

const show = (name, numbers) => {
  const sorted = [...numbers].sort((a, b) => a - b);
  const at = (part) => sorted[Math.min(sorted.length - 1, Math.floor(sorted.length * part))]?.toFixed(1);
  console.log(`${name.padEnd(34)} median ${at(0.5)} ms, 95% ${at(0.95)} ms, worst ${at(1)} ms (${sorted.length})`);
};

fs.mkdirSync(work, { recursive: true });
makeProject();
fs.rmSync(config, { recursive: true, force: true });
const file = (name) => path.join(project, name);
const typing = (count) => 'type:a|'.repeat(count);
const cold = await play(`open:${file('web/m1.ts')}|open:${file('app/m2.py')}|open:${file('web/m3.ts')}|goto:20:0|${typing(120)}`.replace(/\|$/, ''), 12_000);
show('first index', cold.all('indexed'));
show('keypress while indexing', cold.all('key-while-indexing'));
show('keypress', cold.all('key'));
const launches = [];
for (let i = 0; i < 6; i++) launches.push((await play('', 2500)).shown);
show('launch to the window', launches);
const saves = Array.from({ length: 8 }, (_, i) => `goto:20:0|type:export const v${i} = 1;|key:Enter|key:ctrl+S|wait:1500`).join('|');
const save = await play(`open:${file('web/m5.ts')}|${saves}`, 18_000);
show('save to new index', save.all('reindexed'));
console.log(`memory: ${(save.memory.PrivateMemorySize64 / 2 ** 20).toFixed(0)} MB private, ${(save.memory.WorkingSet64 / 2 ** 20).toFixed(0)} MB in use`);
const large = path.join(work, 'large.ts');
const scroll = await play(`open:${large}|wait:1500|${'wheel:800:400:-900|'.repeat(150)}goto:25000:0|${typing(60)}`, 14_000);
show('opening 50k lines', scroll.all('open'));
show('scrolling 50k lines', scroll.all('scroll'));
show('keypress in 50k lines', scroll.all('key'));
execFileSync('git', ['-C', project, 'checkout', '.'], { stdio: 'ignore' });
