import { existsSync, readFileSync } from 'node:fs';
import { homedir } from 'node:os';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { defineConfig, loadEnv } from 'vite';
import react from '@vitejs/plugin-react';

// The API reads PELTYMAIL_BIND from the environment or the project .env.
const { PELTYMAIL_BIND } = process.env.PELTYMAIL_DEV_API_PORT ? { PELTYMAIL_BIND: `127.0.0.1:${process.env.PELTYMAIL_DEV_API_PORT}` } : loadEnv('development', fileURLToPath(new URL('../', import.meta.url)), 'PELTYMAIL_BIND');
const apiTarget = new URL(`http://${PELTYMAIL_BIND || '127.0.0.1:8080'}`);
if (apiTarget.hostname === '0.0.0.0') apiTarget.hostname = '127.0.0.1';
if (apiTarget.hostname === '[::]') apiTarget.hostname = '[::1]';

// Keep local TLS keys outside the Vite workspace and its static directories.
function devHttps() {
  if (process.env.PELTYMAIL_DEV_WEB_PORT) return undefined; // the desktop app, see `make dev-app`
  const dir = join(homedir(), '.config', 'peltymail-dev');
  const cert = join(dir, 'cert.pem');
  const key = join(dir, 'key.pem');
  if (!existsSync(cert) && !existsSync(key)) return undefined;
  return { cert: readFileSync(cert), key: readFileSync(key) };
}

export default defineConfig({
  plugins: [
    react(),
    {
      name: 'preserve-module-scripts',
      transformIndexHtml: {
        order: 'post',
        // Rocket Loader must also skip module tags injected by Vite and React Refresh.
        handler: (html) => html.replace(/<script\b(?![^>]*\bdata-cfasync=)(?=[^>]*\btype="module")/g, '<script data-cfasync="false"'),
      },
    },
  ],
  server: {
    port: 5173,
    https: devHttps(),
    proxy: {
      '/api': { target: apiTarget.origin, changeOrigin: false },
    },
    allowedHosts: ['mail.01032008.xyz', '5173.01032008.xyz'],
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
