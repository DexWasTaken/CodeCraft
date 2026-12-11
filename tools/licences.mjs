// Writes the licences of everything the Windows exe is made of: node tools/licences.mjs LICENCES.txt
import { execFileSync } from 'node:child_process';
import fs from 'node:fs';
import path from 'node:path';

const cargo = (...args) => execFileSync('cargo', args, { encoding: 'utf8', maxBuffer: 1 << 28 });
const target = 'x86_64-pc-windows-msvc';
const all = JSON.parse(cargo('metadata', '--format-version', '1', '--locked', '--filter-platform', target)).packages;
const used = new Set(cargo('tree', '-p', 'codecraft', '--locked', '--target', target, '-e', 'normal', '--prefix', 'none', '--format', '{p}').split(/\r?\n/).map((l) => l.split(' ').slice(0, 2).join(' ')));
const texts = new Map();
const add = (text, name) => texts.set(text, [...(texts.get(text) ?? []), name]);
const isLicence = (name) => /^(licen[cs]e|copying|notice|copyright|unlicense|ofl|ufl)/i.test(name);

function licenceFiles(folder, depth = 0) {
  return fs.readdirSync(folder, { withFileTypes: true }).flatMap((entry) => {
    const whole = path.join(folder, entry.name);
    if (entry.isDirectory()) return depth < 2 && /^(licen[cs]es?|fonts)$/i.test(entry.name) ? licenceFiles(whole, depth + 1) : [];
    // Next to a font, every text is about its licence.
    const font = path.basename(folder) === 'fonts' && entry.name.endsWith('.txt');
    return font || isLicence(entry.name) || /(^|[-_.])(licen[cs]e|ofl|ufl)([-_.]|$)/i.test(entry.name) ? [whole] : [];
  });
}

const ours = (file) => fs.readFileSync(new URL('../' + file, import.meta.url), 'utf8').replace(/\r\n/g, '\n').trim();
add(ours('LICENSE'), 'CodeCraft (MIT)');
add(ours('crates/codecraft/icons/LICENSE'), 'Most line icons: Lucide (ISC) https://lucide.dev');
add(ours('crates/codecraft/packs/go/LICENSE'), 'The Go grammar for tree-sitter (MIT) https://github.com/tree-sitter/tree-sitter-go');
add(ours('crates/codecraft/icons/files/LICENSE'), 'File and folder icons: Material Icon Theme (MIT) https://github.com/material-extensions/vscode-material-icon-theme');
add('MP3 files play with Symphonia, used unchanged.\nIts source: https://github.com/pdeljanov/Symphonia\nThe text of its licence: https://mozilla.org/MPL/2.0/', 'Symphonia (MPL-2.0)');

const without = [];
for (const p of all.filter((p) => p.source && used.has(`${p.name} v${p.version}`))) {
  const name = `${p.name} ${p.version} (${p.license}) ${p.repository ?? ''}`.trim();
  const files = licenceFiles(path.dirname(p.manifest_path));
  for (const file of files) add(fs.readFileSync(file, 'utf8').replace(/\r\n/g, '\n').trim(), name);
  if (!files.length) without.push(`${name}\n  by ${p.authors.join(', ') || 'its contributors'}`);
}
const line = '='.repeat(80);
const parts = [...texts].map(([text, names]) => `${line}\n${[...new Set(names)].join('\n')}\n${line}\n\n${text}\n`);
const rest = `${line}\nThese come without a file of their own. Their licence is in brackets; its text is above.\n${line}\n\n${without.join('\n')}\n`;
fs.writeFileSync(process.argv[2], `CodeCraft's own licence comes first, then those of the work of others it is made with.\n\n${parts.join('\n')}\n${rest}`);
console.log(`${texts.size} texts; ${without.length} parts without a file: ${without.map((w) => w.split(' ')[0]).join(', ')}`);
