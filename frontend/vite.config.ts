import react from '@vitejs/plugin-react';
import { defineConfig } from 'vite';

export default defineConfig({
	plugins: [react()],
	clearScreen: false,
	server: {
		port: 5173,
		strictPort: true,
		watch: {
			// The desktop shell keeps a Rust build tree here; watching it makes
			// the dev server crash on locked build artifacts.
			ignored: ['**/src-tauri/**']
		}
	},
	build: {
		outDir: 'dist',
		emptyOutDir: true
	}
});
