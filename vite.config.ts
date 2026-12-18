import { defineConfig } from 'vite';
import react from '@vitejs/plugin-react';

export default defineConfig(({ command }) => ({
  plugins: [react()],
  clearScreen: false,
  // A distributable bundle is never the dev server, even if the shell left NODE_ENV=development.
  define: command === 'build' ? { 'import.meta.env.DEV': 'false', 'import.meta.env.PROD': 'true' } : {},
}));
