// Copies the brand assets the interface needs from design/ into desktop/ui/assets.
// Run it after a change in design/: node desktop/ui-dev/sync-assets.mjs
import { copyFile, mkdir, readdir, readFile, writeFile } from 'node:fs/promises';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';

const repo = join(dirname(fileURLToPath(import.meta.url)), '..', '..');
const design = join(repo, 'design');
const out = join(repo, 'desktop', 'ui', 'assets');
await mkdir(join(out, 'fonts'), { recursive: true });

await copyFile(join(design, 'tokens.css'), join(out, 'tokens.css'));
for (const file of ['archivo-variable.woff2', 'OFL.txt']) {
  await copyFile(join(design, 'fonts', file), join(out, 'fonts', file));
}

const extra = ['icon.svg'];
const icons = (await readdir(join(design, 'icons'))).filter((f) => f.endsWith('.svg')).sort();
const symbols = [];
for (const file of icons) {
  const svg = await readFile(join(design, 'icons', file), 'utf8');
  const [, attrs, body] = svg.match(/<svg([^>]*)>([\s\S]*)<\/svg>/);
  const keep = [...attrs.matchAll(/([\w-]+)="([^"]*)"/g)]
    .filter(([, k]) => k === 'viewBox' || k.startsWith('stroke') || k === 'fill')
    .map(([, k, v]) => `${k}="${v}"`).join(' ');
  symbols.push(`<symbol id="${file.slice(0, -4)}" ${keep}>${body.trim()}</symbol>`);
}
await writeFile(join(out, 'icons.svg'), `<svg xmlns="http://www.w3.org/2000/svg">\n${symbols.join('\n')}\n</svg>\n`);

for (const file of extra) {
  await copyFile(join(design, file), join(out, file)).catch(() => console.warn(`design/${file} is missing`));
}
console.log(`${icons.length} icons`);
