import { defineConfig } from 'vite'
import { world } from './world.ts'

// Names without a hash: the program serves exactly these files, with an ETag.
export default defineConfig({
  oxc: { jsx: { runtime: 'automatic', importSource: 'preact' } },
  plugins: [{ name: 'world', apply: 'build', generateBundle() { this.emitFile({ type: 'asset', fileName: 'world.json', source: world() }) } }],
  build: {
    modulePreload: false,
    rollupOptions: {
      output: { entryFileNames: 'app.js', assetFileNames: 'app.[ext]', inlineDynamicImports: true },
    },
  },
  server: { proxy: { '/api': 'http://127.0.0.1:5602' } },
})
