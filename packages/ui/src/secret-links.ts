/**
 * Secret links' encryption (ADR-148), shared by the web app (which
 * encrypts) and the portal (which decrypts). AES-256-GCM with a random
 * key that only ever travels in the link's #fragment: the server gets the
 * ciphertext, never the key. The same format as `huxley_secret_links::
 * seal_payload` in Rust: base64 of the 12-byte nonce, then the ciphertext
 * and tag, of the JSON `{ v: 1, text?, file?: { name, type, data } }`
 * (`data` in base64); the key is 32 bytes in base64url without padding.
 */

export interface SecretFile {
	name: string;
	type: string;
	data: Uint8Array;
}

export interface SecretPayload {
	text?: string;
	file?: SecretFile;
}

interface PayloadJson {
	v: number;
	text?: string;
	file?: { name: string; type: string; data: string };
}

function toBase64(bytes: Uint8Array): string {
	let binary = '';
	const chunk = 0x8000;
	for (let i = 0; i < bytes.length; i += chunk) {
		binary += String.fromCharCode(...bytes.subarray(i, i + chunk));
	}
	return btoa(binary);
}

function fromBase64(text: string): Uint8Array<ArrayBuffer> {
	const binary = atob(text);
	const out = new Uint8Array(binary.length);
	for (let i = 0; i < binary.length; i++) out[i] = binary.charCodeAt(i);
	return out;
}

const toBase64Url = (bytes: Uint8Array) =>
	toBase64(bytes).replaceAll('+', '-').replaceAll('/', '_').replace(/=+$/, '');

function fromBase64Url(text: string): Uint8Array<ArrayBuffer> {
	const b64 = text.replaceAll('-', '+').replaceAll('_', '/');
	return fromBase64(b64 + '='.repeat((4 - (b64.length % 4)) % 4));
}

/** Encrypts a payload with a new key: `{ payload, key }`, key for the #fragment. */
export async function encryptSecret(
	secret: SecretPayload
): Promise<{ payload: string; key: string }> {
	const json: PayloadJson = { v: 1 };
	if (secret.text !== undefined) json.text = secret.text;
	if (secret.file)
		json.file = {
			name: secret.file.name,
			type: secret.file.type,
			data: toBase64(secret.file.data)
		};
	const raw = crypto.getRandomValues(new Uint8Array(32));
	const nonce = crypto.getRandomValues(new Uint8Array(12));
	const key = await crypto.subtle.importKey('raw', raw, 'AES-GCM', false, ['encrypt']);
	const sealed = new Uint8Array(
		await crypto.subtle.encrypt(
			{ name: 'AES-GCM', iv: nonce },
			key,
			new TextEncoder().encode(JSON.stringify(json))
		)
	);
	const out = new Uint8Array(nonce.length + sealed.length);
	out.set(nonce);
	out.set(sealed, nonce.length);
	return { payload: toBase64(out), key: toBase64Url(raw) };
}

/** Decrypts a payload with the key from the link. Throws if they don't fit. */
export async function decryptSecret(payload: string, key: string): Promise<SecretPayload> {
	const bytes = fromBase64(payload);
	const raw = fromBase64Url(key);
	if (raw.length !== 32 || bytes.length < 12 + 16) throw new Error('not a secret link payload');
	const cryptoKey = await crypto.subtle.importKey('raw', raw, 'AES-GCM', false, ['decrypt']);
	const plain = await crypto.subtle.decrypt(
		{ name: 'AES-GCM', iv: bytes.subarray(0, 12) },
		cryptoKey,
		bytes.subarray(12)
	);
	const json = JSON.parse(new TextDecoder().decode(plain)) as PayloadJson;
	const out: SecretPayload = {};
	if (typeof json.text === 'string') out.text = json.text;
	if (json.file)
		out.file = { name: json.file.name, type: json.file.type, data: fromBase64(json.file.data) };
	return out;
}

/** A link's key, as typed into a link: base64url of 32 bytes. */
export const looksLikeKey = (key: string) => /^[A-Za-z0-9_-]{43}$/.test(key);
