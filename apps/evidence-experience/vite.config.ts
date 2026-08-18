import { defineConfig } from 'vite'
import react from '@vitejs/plugin-react'
import path from 'node:path'

export default defineConfig({
  plugins: [react()],
  server: {
    host: '0.0.0.0',
    port: 4317,
    strictPort: true,
    allowedHosts: ['private-host.example'],
    fs: {
      allow: [path.resolve(import.meta.dirname, '../..')],
    },
  },
  preview: {
    host: '0.0.0.0',
    port: 4317,
    strictPort: true,
    allowedHosts: ['private-host.example'],
  },
})
