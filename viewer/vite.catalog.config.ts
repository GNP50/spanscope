import { resolve } from 'node:path';
import { defineConfig } from 'vite';

/** The page of `catalog`, which lists many projects. It uses no library. */
export default defineConfig({
  base: './',
  build: {
    target: 'es2022',
    outDir: 'dist-catalog',
    rollupOptions: { input: resolve(import.meta.dirname, 'catalog.html') },
  },
});
