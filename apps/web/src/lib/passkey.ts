/**
 * Browser side of passkey ceremonies. The API returns WebAuthn options as
 * JSON (`{ publicKey: … }` with base64url binary fields) and accepts the
 * browser's `PublicKeyCredential.toJSON()` back, so this only bridges the
 * two with the native JSON helpers (Chrome 129+, Firefox 119+, Safari 18.4+).
 */

type Options = { publicKey: Record<string, unknown> };

/** Whether this browser can use passkeys with Huxley. */
export function passkeysSupported(): boolean {
	return (
		typeof window !== 'undefined' &&
		typeof window.PublicKeyCredential !== 'undefined' &&
		typeof PublicKeyCredential.parseRequestOptionsFromJSON === 'function'
	);
}

/** The user dismissed the prompt or it timed out: not worth an error message. */
export function isCancelled(error: unknown): boolean {
	return error instanceof DOMException && error.name === 'NotAllowedError';
}

/** Creates a passkey from registration options. */
export async function createPasskey(options: Options): Promise<unknown> {
	const publicKey = PublicKeyCredential.parseCreationOptionsFromJSON(
		options.publicKey as unknown as PublicKeyCredentialCreationOptionsJSON
	);
	const credential = (await navigator.credentials.create({ publicKey })) as PublicKeyCredential;
	return credential.toJSON();
}

/** Signs a sign-in challenge with a passkey. */
export async function usePasskey(options: Options): Promise<unknown> {
	const publicKey = PublicKeyCredential.parseRequestOptionsFromJSON(
		options.publicKey as unknown as PublicKeyCredentialRequestOptionsJSON
	);
	const credential = (await navigator.credentials.get({ publicKey })) as PublicKeyCredential;
	return credential.toJSON();
}

/** POSTs JSON to one of the app's own endpoints and returns the JSON reply. */
export async function postJson<T>(
	url: string,
	body: unknown = {}
): Promise<{ ok: boolean; data: T }> {
	const response = await fetch(url, {
		method: 'POST',
		headers: { 'content-type': 'application/json' },
		body: JSON.stringify(body)
	});
	const data = (await response.json().catch(() => ({}))) as T;
	return { ok: response.ok, data };
}

/**
 * "Sign In Again" (ADR-124): back through the identity provider `provider`,
 * which must ask for the sign-in again, then to `next` (an app path). Adding
 * a passkey without a password needs a single sign-on under 5 minutes old.
 */
export function signInAgainHref(provider: string, next: string): string {
	return `/login/oidc/start/${encodeURIComponent(provider)}?reauth=1&next=${encodeURIComponent(next)}`;
}

/**
 * Text for `?sign_in_again=` when signing in again didn't work. `provider`
 * is the identity provider's name, for problems with its set-up.
 */
export function signInAgainError(reason: string | null, provider?: string | null): string | null {
	switch (reason) {
		case null:
		case '1':
			return null;
		case 'cancelled':
			return 'Signing in again was cancelled.';
		case 'not-reauthenticated':
			return "Your identity provider didn't ask you to sign in again. Try again.";
		case 'no-auth-time': {
			// Trying again won't help: the provider must be set up to send it.
			const name = provider ?? 'Your identity provider';
			return `${name} didn't say when you signed in, so Huxley can't confirm you signed in again. An administrator needs to set ${provider ?? 'it'} to include auth_time in its sign-in tokens.`;
		}
		default:
			return "Signing in again didn't work. Try again.";
	}
}
