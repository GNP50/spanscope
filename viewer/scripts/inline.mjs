import { readFileSync, writeFileSync, mkdirSync } from 'node:fs';
import { resolve, dirname, relative } from 'node:path';
import { execFileSync } from 'node:child_process';
import { createHash } from 'node:crypto';

const root = resolve(import.meta.dirname, '..');
const htmlPath = resolve(root, 'dist/index.html');
const html = readFileSync(htmlPath, 'utf8');
const script = html.match(/<script type="module"[^>]* src="([^"]+)"[^>]*><\/script>/);
const style = html.match(/<link rel="stylesheet"[^>]* href="([^"]+)"[^>]*>/);
if (!script || !style) throw new Error('Vite output changed: expected one JS and one CSS asset');
const asset = (reference) => resolve(root, 'dist', reference.replace(/^\.\//, ''));
const placeholder = '__SKEINMAP_WASM__';
const source = readFileSync(asset(script[1]), 'utf8');
if (source.split(placeholder).length !== 2) throw new Error('skeinmap changed: expected one WebAssembly placeholder');
const wasm = readFileSync(resolve(root, 'node_modules/skeinmap/dist/skeinmap_wasm_bg.wasm')).toString('base64');
// The policy below hashes this text, so whitespace-only lines go before that, and
// line ends match what the HTML parser produces.
const js = source.replace(placeholder, wasm).replace(/<\/script/gi, '<\\/script').replace(/\r\n?/g, '\n').replace(/^ +$/gm, '');
const css = readFileSync(asset(style[1]), 'utf8').replace(/<\/style/gi, '<\\/style');
// The report is a single file people copy around on its own, so the third-party
// attributions have to travel inside it, not only beside it in the repository.
const notices = readFileSync(resolve(root, '../THIRD-PARTY-NOTICES.md'), 'utf8').replace(/--+>/g, '-->');
const credit = `<!--\nThis report embeds third-party libraries. Their licenses follow.\nspanscope itself is MIT OR Apache-2.0.\n\n${notices}\n-->\n`;
// Profiles are untrusted text. Only this build's script runs, inline event handlers
// do not, and nothing can be sent anywhere. Ajv compiles the schema with `Function`,
// and skeinmap loads its WebAssembly from a data URL.
const policy = [
  "default-src 'none'",
  `script-src 'sha256-${createHash('sha256').update(js).digest('base64')}' 'unsafe-eval'`,
  "style-src 'unsafe-inline'",
  'worker-src blob: data:',
  'connect-src data:',
  'img-src data: blob:',
  'font-src data:',
  "base-uri 'none'",
  "form-action 'none'",
].join('; ');
const charset = '<meta charset="UTF-8" />';
if (!html.includes(charset)) throw new Error('index.html changed: expected the charset declaration');
const bundled = credit + html.replace(charset, () => `${charset}\n  <meta http-equiv="Content-Security-Policy" content="${policy}" />`).replace(script[0], () => `<script type="module">${js}</script>`).replace(style[0], () => `<style>${css}</style>`).replace(/^ +$/gm, '');
if (/\b(?:src|href)="(?:\.?\/)?assets\//.test(bundled)) throw new Error('external asset reference remains');
if (!bundled.includes('__SPANSCOPE_BOOTSTRAP__')) throw new Error('bootstrap slot disappeared');
const outputs = [
  resolve(root, '../cargo-spanscope/assets/viewer.html'),
  resolve(root, '../spanscope-core/assets/viewer.html'),
];
if (process.argv.includes('--check')) {
  // The WebAssembly embeds the compiler version and local paths of the machine
  // that built it, so its bytes and the script hash are left out of the comparison.
  const comparable = (text) => text.replace(/data:application\/wasm;base64,[A-Za-z0-9+/=]+/g, 'data:application/wasm').replace(/'sha256-[A-Za-z0-9+/=]+'/, "'sha256'");
  // CI builds first, which rewrites the working copies: compare what was committed.
  const committed = process.argv.includes('--committed');
  for (const path of outputs) {
    const current = committed
      ? execFileSync('git', ['show', `HEAD:./${relative(root, path).replaceAll('\\', '/')}`], { cwd: root, encoding: 'utf8', maxBuffer: 1 << 28 })
      : readFileSync(path, 'utf8');
    if (comparable(current) !== comparable(bundled)) throw new Error(`${path} is stale: npm run build`);
  }
} else {
  for (const path of outputs) { mkdirSync(dirname(path), { recursive: true }); writeFileSync(path, bundled); }
  console.log(`single HTML asset: ${Buffer.byteLength(bundled)} bytes`);
}
