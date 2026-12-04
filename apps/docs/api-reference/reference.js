// The API reference (Scalar, served from this site; see
// scripts/copy-openapi.mjs). Nothing goes to Scalar's services: no
// telemetry, AI agent, MCP, request proxy or hosted fonts. "Try it" sends
// requests from the browser straight to the server you enter.
Scalar.createApiReference('#app', {
	url: '/api/v1/openapi.json',
	documentDownloadType: 'json',
	servers: [
		{
			url: 'https://{host}',
			description: 'Your Huxley server',
			variables: { host: { default: 'huxley.example.com' } }
		}
	],
	telemetry: false,
	agent: { disabled: true },
	mcp: { disabled: true },
	withDefaultFonts: false,
	showDeveloperTools: 'never',
	persistAuth: false,
	metaData: { title: 'API reference · Huxley' }
});
