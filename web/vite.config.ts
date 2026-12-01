import { defineConfig } from 'vite';
import react from '@vitejs/plugin-react';

export default defineConfig({
  plugins: [react()],
  server: {
    port: 5173,
    proxy: {
      '/api': { target: 'http://127.0.0.1:18080', changeOrigin: false },
    },
    allowedHosts: ['mail.01032008.xyz'],
  },
  build: {
    target: 'es2020',
    chunkSizeWarningLimit: 900,
    rolldownOptions: {
      output: {
        codeSplitting: {
          groups: [
            {
              name: 'mantine',
              test: /node_modules[\\/]@mantine[\\/](core|hooks|notifications|modals)/,
            },
            {
              name: 'editor',
              test: /node_modules[\\/](@tiptap[\\/](react|starter-kit)|@mantine[\\/]tiptap)/,
            },
            {
              name: 'react',
              test: /node_modules[\\/](react|react-dom|react-router|@tanstack[\\/]react-query)/,
            },
          ],
        },
      },
    },
  },
});
