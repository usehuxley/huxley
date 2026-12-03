import { defineConfig } from '@playwright/test';

export default defineConfig({
	webServer: { command: 'pnpm build && pnpm preview', port: 4173 },
	testMatch: '**/*.e2e.{ts,js}',
	// The setup wizard runs on its own, first, on a fresh instance (E2E_SETUP).
	testIgnore: process.env.E2E_SETUP ? [] : ['**/setup.svelte.e2e.ts']
});
