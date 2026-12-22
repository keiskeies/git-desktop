import { defineConfig } from 'vite';
import react from '@vitejs/plugin-react';

// Desktop app served from the Tauri asset protocol; relative base keeps the
// bundle portable between dev server and packaged shell.
export default defineConfig({
  base: './',
  plugins: [react()],
  server: {
    // Not Tauri's default 1420: another desktop project on this machine runs its
    // own Vite there, and `strictPort` below means a shell built against 1420
    // silently loads *that* app's page instead of failing — a blank-looking window
    // with someone else's UI in it. `devUrl` in src-tauri/tauri.conf.json must
    // match this port; both, plus the two docs mentions, are the whole list.
    port: 1450,
    strictPort: true,
    // Bind IPv4 explicitly. On Windows the default bind resolves to `::1` only,
    // and WebView2 opens `devUrl` through `127.0.0.1` first — the shell then paints
    // a white window while the browser (which falls back across both families)
    // still works. Pinning the family removes that mismatch for every client.
    host: '127.0.0.1',
  },
  build: {
    target: 'es2022',
    sourcemap: false,
    chunkSizeWarningLimit: 1600,
  },
});
