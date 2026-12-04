// The API reference (Scalar, served from this site; see
// scripts/copy-openapi.mjs). Nothing goes to Scalar's services: no
// telemetry, AI agent, MCP, request proxy or hosted fonts. No "Try it"
// client: Huxley's API doesn't allow cross-origin requests, so a browser on
// this site can't call your server. The code samples show the calls, with
// the Authorization header, for the server you enter.
Scalar.createApiReference('#app', {
	url: '/api/v1/openapi.json',
	documentDownloadType: 'json',
	hideClientButton: true,
	hideTestRequestButton: true,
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
