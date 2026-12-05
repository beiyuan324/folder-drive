import { defineConfig, normalizePath } from 'vite';
import vue from '@vitejs/plugin-vue';
import path from 'node:path';
import backendDefaults from './src-tauri/backend-defaults.json';
import { DESIGN_TOKENS } from './src/styles/tokens';

const globalStyles = normalizePath(path.resolve(__dirname, 'src/styles/global.css'));
const cssThemeTokens = {
  accent: 'accent',
  'accent-hover': 'accentHover',
  surface: 'surface',
  sidebar: 'sidebar',
  hover: 'hover',
  success: 'success',
  warning: 'warning',
  danger: 'error',
  info: 'info',
} as const;

export default defineConfig({
  plugins: [
    vue(),
    {
      name: 'folder-drive-theme-tokens',
      enforce: 'pre',
      transform(css, id) {
        if (id.split('?')[0] !== globalStyles) return;
        return css.replace(/@theme-tokens (light|dark);/g, (_, mode: 'light' | 'dark') =>
          Object.entries(cssThemeTokens)
            .map(([name, key]) => `--${name}: ${DESIGN_TOKENS[mode][key]};`)
            .join('\n  '),
        );
      },
    },
  ],
  resolve: {
    alias: { '@': path.resolve(__dirname, 'src') },
  },
  server: {
    port: 5173,
    strictPort: false,
    proxy: {
      '/api': {
        target: `http://127.0.0.1:${backendDefaults.port}`,
        changeOrigin: true,
      },
    },
  },
  build: {
    outDir: 'dist',
    target: 'es2022',
    chunkSizeWarningLimit: 1200,
  },
  clearScreen: false,
});
