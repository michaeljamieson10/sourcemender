import { defineConfig } from 'vite'
import react from '@vitejs/plugin-react'
import path from 'node:path'

const allowedHosts = (process.env.SOURCEMENDER_ALLOWED_HOSTS ?? '')
  .split(',')
  .map((host) => host.trim())
  .filter(Boolean)

export default defineConfig({
  plugins: [react()],
  server: {
    host: '0.0.0.0',
    port: 4317,
    strictPort: true,
    allowedHosts,
    fs: {
      allow: [path.resolve(import.meta.dirname, '../..')],
    },
  },
  preview: {
    host: '0.0.0.0',
    port: 4317,
    strictPort: true,
    allowedHosts,
  },
})
