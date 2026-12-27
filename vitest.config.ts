import path from 'node:path';
import { defineConfig } from 'vitest/config';

const pkg = (name: string) => path.resolve(import.meta.dirname, `packages/${name}/dist/index.js`);

export default defineConfig({
  resolve: {
    alias: {
      '@r2/core': pkg('r2-core'),
      '@r2/policy': pkg('r2-policy'),
      '@r2/store': pkg('r2-store'),
      '@r2/protocol': pkg('r2-protocol'),
      '@r2/agents': pkg('r2-agents'),
      '@r2/git': pkg('r2-git'),
      '@r2/literature': pkg('r2-literature'),
      '@r2/science': pkg('r2-science'),
      '@r2/manuscript': pkg('r2-manuscript'),
      '@r2/runtime': pkg('r2-runtime'),
      '@r2/tui': pkg('r2-tui'),
    },
  },
  test: {
    include: ['tests/**/*.test.ts'],
    testTimeout: 30_000,
  },
});
