// Picks the file and folder icons of Material Icon Theme that CodeCraft ships, and writes the table that finds them.
// Usage: node tools/fileicons.mjs C:\path\to\unpacked\material-icon-theme\package
// Run it again, and then `cargo fmt`, to change the list below or to update the icons.
import fs from 'node:fs';
import path from 'node:path';

const here = new URL('..', import.meta.url);
const source = process.argv[2];
if (!source) throw new Error('Give the folder of the unpacked material-icon-theme package.');
const manifest = JSON.parse(fs.readFileSync(path.join(source, 'dist', 'material-icons.json'), 'utf8'));
const version = JSON.parse(fs.readFileSync(path.join(source, 'package.json'), 'utf8')).version;

// What gets an icon of its own. Everything else gets the plain file or folder.
const extensions = `
ts tsx mts cts d.ts d.mts d.cts test.ts spec.ts test.tsx spec.tsx test.js spec.js test.jsx spec.jsx
js jsx mjs cjs py pyi pyw ipynb rs java jar class kt kts scala groovy gradle c h cpp cc cxx hpp hh cs fs go rb rake php swift m dart lua r pl
sh bash zsh fish ps1 psm1 bat cmd sql graphql gql proto hs elm ex exs erl clj lisp zig nim jl tf tfvars vue svelte astro
html htm css scss sass less styl xml xsl svg json jsonc json5 yaml yml toml ini cfg conf properties env
md markdown mdx rst txt tex csv tsv log lock pdf doc docx xls xlsx ppt pptx zip tar gz tgz rar 7z
png jpg jpeg gif webp ico bmp tiff avif psd ai mp3 wav ogg flac m4a aac mp4 mov avi mkv webm ttf otf woff woff2
exe dll so wasm bin map pyc
`.split(/\s+/).filter(Boolean);

const names = `
package.json package-lock.json yarn.lock pnpm-lock.yaml bun.lockb tsconfig.json jsconfig.json deno.json
dockerfile docker-compose.yml docker-compose.yaml compose.yml compose.yaml .dockerignore
.gitignore .gitattributes .gitmodules .editorconfig .env .npmrc .nvmrc .prettierrc .prettierignore .eslintrc .eslintrc.json .eslintrc.js .eslintignore
eslint.config.js eslint.config.mjs eslint.config.ts prettier.config.js vite.config.ts vite.config.js webpack.config.js rollup.config.js
next.config.js next.config.mjs tailwind.config.js tailwind.config.ts postcss.config.js babel.config.js .babelrc jest.config.js jest.config.ts vitest.config.ts
cargo.toml cargo.lock rust-toolchain.toml rustfmt.toml clippy.toml pyproject.toml requirements.txt setup.py pipfile poetry.lock ruff.toml pytest.ini tox.ini
readme.md license license.md licence changelog.md contributing.md makefile cmakelists.txt go.mod go.sum gemfile .gitlab-ci.yml
`.split(/\s+/).filter(Boolean);

const folders = `
src source lib app apps components pages public static assets images img icons fonts styles css test tests __tests__ spec docs doc
node_modules dist build out target bin .git .github .vscode config configs scripts utils helpers hooks services api routes controllers models views
middleware types interfaces vendor tmp temp logs cache coverage migrations docker .venv venv env __pycache__ tools examples packages
`.split(/\s+/).filter(Boolean);

const light = manifest.light;
const names_ = new Map(); // key -> icon
const extensions_ = new Map();
const folders_ = new Map();
const lightOf = new Map(); // dark icon -> light icon

function take(into, key, dark, lightMap) {
  if (!dark) return false;
  into.set(key, dark);
  const alt = lightMap?.[key];
  if (alt) {
    if (lightOf.has(dark) && lightOf.get(dark) !== alt) throw new Error(`Two light icons for ${dark}: ${lightOf.get(dark)} and ${alt}`);
    lightOf.set(dark, alt);
  }
  return true;
}

const missing = [];
for (const key of extensions) if (!take(extensions_, key, manifest.fileExtensions[key], light.fileExtensions)) missing.push(key);
for (const key of names) if (!take(names_, key, manifest.fileNames[key], light.fileNames)) missing.push(key);
for (const key of folders) if (!take(folders_, key, manifest.folderNames[key], light.folderNames)) missing.push(`${key}/`);
console.log('Not in Material Icon Theme:', missing.join(' ') || 'nothing');

const wanted = new Set([manifest.file, manifest.folder, manifest.folderExpanded]);
for (const icon of [...extensions_.values(), ...names_.values()]) wanted.add(icon);
for (const [key, icon] of folders_) {
  if (manifest.folderNamesExpanded[key] !== `${icon}-open`) throw new Error(`${icon} does not open as ${icon}-open`);
  wanted.add(icon);
  wanted.add(`${icon}-open`);
}
for (const icon of lightOf.values()) wanted.add(icon);

const out = new URL('crates/codecraft/icons/files/', here);
fs.rmSync(out, { recursive: true, force: true });
fs.mkdirSync(out, { recursive: true });
let bytes = 0;
const files = [...wanted].sort();
for (const icon of files) {
  const svg = path.join(source, 'icons', `${icon}.svg`);
  if (!fs.existsSync(svg)) throw new Error(`No icon file for ${icon}`);
  fs.copyFileSync(svg, new URL(`${icon}.svg`, out));
  bytes += fs.statSync(svg).size;
}
fs.copyFileSync(path.join(source, 'LICENSE'), new URL('LICENSE', out));
fs.writeFileSync(
  new URL('README.md', out),
  `File and folder icons from [Material Icon Theme](https://github.com/material-extensions/vscode-material-icon-theme) ${version} (MIT, see LICENSE).\n` +
    `Made by \`node tools/fileicons.mjs\`; the list of names is in that script and the table that finds them is \`src/fileicons/table.rs\`.\n` +
    `The logos in some icons belong to their owners; the licence covers the drawings only.\n`,
);

const pairs = (map) => [...map].sort(([a], [b]) => (a < b ? -1 : a > b ? 1 : 0)).map(([k, v]) => `    (${JSON.stringify(k)}, ${JSON.stringify(v)}),`).join('\n');
const trios = (map) => [...map].sort(([a], [b]) => (a < b ? -1 : a > b ? 1 : 0)).map(([k, v]) => `    (${JSON.stringify(k)}, ${JSON.stringify(v)}, ${JSON.stringify(`${v}-open`)}),`).join('\n');
const table = `//! The icon of each file name, extension and folder name. Made by tools/fileicons.mjs from Material Icon Theme ${version}; don't edit by hand.

/// Whole file names, in lower case, sorted.
pub static NAMES: &[(&str, &str)] = &[
${pairs(names_)}
];

/// Extensions without the dot, in lower case, sorted. Some have two parts, such as \`d.ts\`.
pub static EXTENSIONS: &[(&str, &str)] = &[
${pairs(extensions_)}
];

/// Folder names, in lower case, sorted, with the icon of the folder closed and open.
pub static FOLDERS: &[(&str, &str, &str)] = &[
${trios(folders_)}
];

/// Icons with another drawing for light themes, sorted by the first.
pub static LIGHT: &[(&str, &str)] = &[
${pairs(lightOf)}
];

/// Every icon: its name, the address egui keeps it under, and the SVG itself. Sorted by name.
pub static ICONS: &[(&str, &str, &[u8])] = &[
${files.map((i) => `    (${JSON.stringify(i)}, "bytes://files/${i}.svg", include_bytes!("../../icons/files/${i}.svg")),`).join('\n')}
];
`;
fs.mkdirSync(new URL('crates/codecraft/src/fileicons/', here), { recursive: true });
fs.writeFileSync(new URL('crates/codecraft/src/fileicons/table.rs', here), table);
console.log(`${files.length} icons, ${(bytes / 1024).toFixed(0)} KB; ${names_.size} names, ${extensions_.size} extensions, ${folders_.size} folders, ${lightOf.size} light`);
