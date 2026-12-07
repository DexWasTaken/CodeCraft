// A long run, off the screen: node tools/soak.mjs path/to/codecraft.exe minutes [folder]
// It plays one script over and over (open, edit, undo, save, search, run, terminal, Git, another folder), changes
// branches from outside, and reports memory, handles, threads and what was left running. Run measure.mjs first with
// the same folder, as this uses its project.
import { spawn, execFileSync } from 'node:child_process';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';

const exe = path.resolve(process.argv[2] ?? 'target/release/codecraft.exe');
const minutes = Number(process.argv[3] ?? 60);
const work = path.resolve(process.argv[4] ?? path.join(os.tmpdir(), 'codecraft-measure'));
const [project, other, config, log] = ['project', 'other', 'soak-config', 'soak-timings.txt'].map((n) => path.join(work, n));

const git = (...args) => {
  try {
    execFileSync('git', ['-C', project, ...args], { stdio: 'ignore' });
  } catch {
    // The app may hold Git's lock for a moment. The next round tries again.
  }
};
git('checkout', '.');
git('checkout', '-b', 'other-work');
for (let n = 10; n < 40; n++) fs.appendFileSync(path.join(project, `web/m${n}.ts`), 'export const other = 1;\n');
git('-c', 'user.name=x', '-c', 'user.email=x@example.com', 'commit', '-am', 'other work');
git('checkout', '-');
for (const folder of [project, other]) {
  fs.mkdirSync(folder, { recursive: true });
  fs.writeFileSync(path.join(folder, 'hello.js'), "for (let i = 0; i < 500; i++) console.log('line', i);\n");
}
fs.rmSync(config, { recursive: true, force: true });
fs.rmSync(log, { force: true });
fs.mkdirSync(config, { recursive: true });
fs.writeFileSync(path.join(config, 'languages.txt'), `trust ${project}\ntrust ${other}\n`);

const file = (name) => `open:${path.join(project, name)}`;
const edit = (name) => [file(name), 'goto:20:0', 'type:const soak = 1;', 'key:Enter', 'key:ctrl+S', 'wait:300', 'key:ctrl+Z', 'key:ctrl+Z', 'key:ctrl+S', 'wait:300'];
const script = [
  'repeat',
  ...edit('web/m1.ts'),
  ...edit('app/m2.py'),
  ...Array(20).fill('wheel:800:300:-600'),
  'key:ctrl+shift+F', 'wait:300', 'type:reduce', 'wait:1500', 'key:Escape',
  'key:ctrl+shift+A', 'wait:300', 'type:load12', 'wait:500', 'key:Escape', 'key:Escape',
  file('hello.js'), 'wait:200', 'key:shift+F10', 'wait:2500',
  'key:alt+F12', 'wait:1500', 'type:echo soak', 'key:Enter', 'wait:500', 'key:alt+F12',
  'key:alt+0', 'wait:500', 'key:alt+0',
  'key:ctrl+F4', 'key:ctrl+F4',
  `folder:${other}`, 'wait:1500', `folder:${project}`, 'wait:1500',
].join('|');

const env = {
  ...process.env,
  CODECRAFT_CONFIG: config,
  CODECRAFT_TIMINGS: log,
  CODECRAFT_SCRIPT: script,
  CODECRAFT_ASIDE: '1',
  CODECRAFT_CAPTURE: path.join(work, 'soak.png'),
  CODECRAFT_CAPTURE_MS: String(minutes * 60_000),
};
const app = spawn(exe, [project], { env, stdio: 'ignore' });
let code;
const ended = new Promise((done) => app.once('exit', (c) => done((code = c))));

const look = `
$all = Get-CimInstance Win32_Process
$app = Get-Process -Id ${app.pid} -ErrorAction Stop
$ids = @(${app.pid}); $found = @()
do { $next = @($all | Where-Object { $ids -contains $_.ParentProcessId -and $_.CreationDate -ge $app.StartTime -and $found.ProcessId -notcontains $_.ProcessId }); $found += $next; $ids = @($next.ProcessId) } while ($next)
[pscustomobject]@{ memory = [int]($app.PrivateMemorySize64 / 1MB); handles = $app.HandleCount; threads = $app.Threads.Count; children = @($found | ForEach-Object { "$($_.ProcessId) $($_.Name)" }) } | ConvertTo-Json -Compress`;
const state = () => {
  try {
    return JSON.parse(execFileSync('powershell', ['-NoProfile', '-Command', look], { stdio: ['ignore', 'pipe', 'ignore'] }));
  } catch {
    return null;
  }
};

const every = Math.min(60_000, (minutes * 60_000) / 8);
const seen = new Set();
console.log('minute  memory  handles  threads  programs');
for (let round = 1; ; round++) {
  const done = await Promise.race([ended.then(() => true), new Promise((next) => setTimeout(() => next(false), every))]);
  if (done) break;
  git('checkout', round % 2 ? 'other-work' : '-');
  const now = state();
  if (!now) continue;
  for (const child of now.children ?? []) seen.add(child);
  console.log([((round * every) / 60_000).toFixed(1), `${now.memory} MB`, now.handles, now.threads, (now.children ?? []).length].map((x) => String(x).padEnd(8)).join(''));
}
await new Promise((next) => setTimeout(next, 3000));
const running = execFileSync('tasklist', ['/fo', 'csv', '/nh']).toString().split(/\r?\n/).map((l) => l.split('","'));
const left = [...seen].filter((s) => running.some((r) => `${r[1]} ${r[0]?.slice(1)}`.toLowerCase() === s.toLowerCase()));
console.log(`ended with code ${code}; left running: ${left.length ? left.join(', ') : 'nothing'}`);
const opened = fs.readFileSync(log, 'utf8').split('\n').filter((l) => l.includes(' open ')).length;
console.log(`rounds of the script: ${Math.floor(opened / 3)}`);
git('checkout', '.');
