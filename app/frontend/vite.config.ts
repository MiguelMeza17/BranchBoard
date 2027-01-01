import { defineConfig } from 'vite';
import react from '@vitejs/plugin-react';

export default defineConfig({
  plugins: [react()],
  clearScreen: false,
  // Se cargan al abrir un modelo: sin esto, en desarrollo la página se recarga la primera vez.
  optimizeDeps: {
    include: [
      'three',
      'three/examples/jsm/controls/OrbitControls.js',
      'three/examples/jsm/loaders/FBXLoader.js',
      'three/examples/jsm/loaders/OBJLoader.js',
      'three/examples/jsm/loaders/MTLLoader.js',
      'three/examples/jsm/loaders/GLTFLoader.js',
      'three/examples/jsm/loaders/ColladaLoader.js',
      'three/examples/jsm/loaders/TGALoader.js',
    ],
  },
  server: {
    host: '127.0.0.1',
    port: 4300,
    // Dentro de Tauri el puerto tiene que ser fijo (tauri.conf.json apunta a él).
    strictPort: !!process.env.TAURI_ENV_PLATFORM,
    open: false,
  },
});
