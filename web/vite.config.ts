import { defineConfig } from 'vite'

// Names without a hash: the program serves exactly these files, with an ETag.
export default defineConfig({
  oxc: { jsx: { runtime: 'automatic', importSource: 'preact' } },
  build: {
    modulePreload: false,
    rollupOptions: {
      output: { entryFileNames: 'app.js', assetFileNames: 'app.[ext]', inlineDynamicImports: true },
    },
  },
  server: { proxy: { '/api': 'http://127.0.0.1:5602' } },
})
