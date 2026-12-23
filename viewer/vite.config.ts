import type { Plugin } from 'vite';
import { defineConfig } from 'vitest/config';
import react from '@vitejs/plugin-react';
import tailwindcss from '@tailwindcss/vite';

// The compiled WebAssembly differs between machines (compiler version, local
// paths), and the minifier picks names by character frequency. A placeholder
// keeps those bytes out of the bundle; scripts/inline.mjs puts them back.
const wasmPlaceholder: Plugin = {
  name: 'spanscope-wasm-placeholder',
  apply: 'build',
  enforce: 'pre',
  transform(code, id) {
    if (!id.includes('/node_modules/skeinmap/')) return null;
    const url = /new URL\(\s*(["'])[^"']*skeinmap_wasm_bg\.wasm\1\s*,\s*import\.meta\.url\s*\)/g;
    if (!url.test(code)) return null;
    return { code: code.replace(url, 'new URL("data:application/wasm;base64,__SKEINMAP_WASM__")'), map: null };
  },
};

export default defineConfig({
  plugins: [wasmPlaceholder, react(), tailwindcss()],
  base: './',
  // skeinmap resolves its optional WebAssembly with `new URL(..., import.meta.url)`;
  // pre-bundling would break that path in dev.
  optimizeDeps: { exclude: ['skeinmap'] },
  build: {
    target: 'es2022',
    cssCodeSplit: false,
    // Everything ends up inline in one offline HTML file.
    assetsInlineLimit: 100_000_000,
    rollupOptions: { output: { inlineDynamicImports: true } },
  },
  test: { environment: 'node', include: ['tests/**/*.test.ts'] },
});
