/**
 * Browser side of the Huxley agent's hybrid approvals (design §6.10.3.3,
 * ADR-123). Mirrors `huxley-agent-crypto` byte for byte:
 *
 * - the passkey's PRF output unlocks the approver's ML-DSA-87 seed
 *   (`wrap.rs`: HKDF-SHA-384, then AES-256-GCM, bound to the credential);
 * - the seed signs `huxley-agent\napproval v1\nwebauthn+ml-dsa-87\n` and the
 *   approval statement's SHA-384 digest, the same digest the passkey signs
 *   as its WebAuthn challenge.
 *
 * Interop is tested from the Rust side against fixtures made by the copy
 * in apps/web (keep the two the same).
 */
import { ml_dsa87 } from '@noble/post-quantum/ml-dsa.js';

const DOMAIN = 'huxley-agent';
export const APPROVER_WRAP = 'wrap approver key v1';
const enc = new TextEncoder();
/** Bytes backed by a plain ArrayBuffer, as WebCrypto and WebAuthn take them. */
type Bytes = Uint8Array<ArrayBuffer>;

export function b64url(bytes: Uint8Array): string {
	let s = '';
	for (const b of bytes) s += String.fromCharCode(b);
	return btoa(s).replaceAll('+', '-').replaceAll('/', '_').replace(/=+$/, '');
}

export function fromB64url(text: string): Bytes {
	const s = atob(text.replaceAll('-', '+').replaceAll('_', '/'));
	const out = new Uint8Array(s.length);
	for (let i = 0; i < s.length; i++) out[i] = s.charCodeAt(i);
	return out;
}

function concat(...parts: Uint8Array[]): Bytes {
	const out = new Uint8Array(parts.reduce((n, p) => n + p.length, 0));
	let i = 0;
	for (const p of parts) {
		out.set(p, i);
		i += p.length;
	}
	return out;
}

/** The PRF input for a purpose: the first 32 bytes of SHA-384 of its label. */
export async function prfSalt(label: string): Promise<Bytes> {
	const digest = await crypto.subtle.digest('SHA-384', enc.encode(`${DOMAIN}\nprf salt\n${label}`));
	return new Uint8Array(digest).slice(0, 32);
}

async function wrapKey(prf: Bytes, label: string): Promise<CryptoKey> {
	if (prf.length < 32) throw new Error('PRF output too short');
	const ikm = await crypto.subtle.importKey('raw', prf, 'HKDF', false, ['deriveKey']);
	return crypto.subtle.deriveKey(
		{
			name: 'HKDF',
			hash: 'SHA-384',
			salt: enc.encode(`${DOMAIN}\n${label}`),
			info: enc.encode('aes-256-gcm key')
		},
		ikm,
		{ name: 'AES-GCM', length: 256 },
		false,
		['encrypt', 'decrypt']
	);
}

export interface Wrapped {
	credentialId: string;
	nonce: string;
	ciphertext: string;
}

function aad(label: string, credentialId: string): Bytes {
	return enc.encode(`${DOMAIN}\n${label}\n${credentialId}`);
}

/** Wraps `seed` under a passkey's PRF output (see `wrap.rs`). */
export async function wrapSeed(
	prf: Bytes,
	label: string,
	credentialId: string,
	seed: Bytes
): Promise<Wrapped> {
	const nonce = crypto.getRandomValues(new Uint8Array(12));
	const ct = await crypto.subtle.encrypt(
		{ name: 'AES-GCM', iv: nonce, additionalData: aad(label, credentialId) },
		await wrapKey(prf, label),
		seed
	);
	return { credentialId, nonce: b64url(nonce), ciphertext: b64url(new Uint8Array(ct)) };
}

export async function unwrapSeed(prf: Bytes, label: string, wrapped: Wrapped): Promise<Bytes> {
	const plain = await crypto.subtle.decrypt(
		{
			name: 'AES-GCM',
			iv: fromB64url(wrapped.nonce),
			additionalData: aad(label, wrapped.credentialId)
		},
		await wrapKey(prf, label),
		fromB64url(wrapped.ciphertext)
	);
	return new Uint8Array(plain);
}

/** A new approver key: its seed (to wrap) and public key (to register). */
export function newApproverKey(): { seed: Bytes; publicKey: string } {
	const seed = crypto.getRandomValues(new Uint8Array(32));
	return { seed, publicKey: b64url(ml_dsa87.keygen(seed).publicKey) };
}

/** The approval's post-quantum half: ML-DSA-87 over the statement digest. */
export function signApproval(seed: Uint8Array, digest: Uint8Array): string {
	const { secretKey } = ml_dsa87.keygen(seed);
	const message = concat(enc.encode(`${DOMAIN}\napproval v1\nwebauthn+ml-dsa-87\n`), digest);
	const signature = ml_dsa87.sign(message, secretKey);
	secretKey.fill(0);
	return b64url(signature);
}

/** One passkey touch: an assertion over `challenge` and the PRF output. */
export interface Touch {
	assertion: {
		credentialId: string;
		authenticatorData: string;
		clientDataJson: string;
		signature: string;
	};
	prf: Bytes;
}

/**
 * Asks for a passkey (one of `credentialIds`) to sign `challenge` with
 * user verification, and to evaluate the PRF at `prfSalt` in the same
 * ceremony.
 */
export async function touch(
	rpId: string,
	credentialIds: string[],
	challenge: Bytes,
	prfSalt: Bytes
): Promise<Touch> {
	const credential = (await navigator.credentials.get({
		publicKey: {
			challenge,
			rpId,
			userVerification: 'required',
			allowCredentials: credentialIds.map((id) => ({
				type: 'public-key' as const,
				id: fromB64url(id)
			})),
			extensions: { prf: { eval: { first: prfSalt } } }
		}
	})) as PublicKeyCredential | null;
	if (!credential) throw new Error('No passkey was used.');
	const response = credential.response as AuthenticatorAssertionResponse;
	const prf = credential.getClientExtensionResults().prf?.results?.first;
	if (!prf) {
		throw new Error(
			"This passkey can't unlock an approver key (it doesn't support the PRF extension). Use a passkey from a password manager, phone or recent security key."
		);
	}
	return {
		assertion: {
			credentialId: b64url(new Uint8Array(credential.rawId)),
			authenticatorData: b64url(new Uint8Array(response.authenticatorData)),
			clientDataJson: b64url(new Uint8Array(response.clientDataJSON)),
			signature: b64url(new Uint8Array(response.signature))
		},
		prf: new Uint8Array(prf as ArrayBuffer)
	};
}

/** SHA-384 of `huxley-agent\napproval v1\n` and the statement (`approval::digest`). */
export async function approvalDigest(statement: Uint8Array): Promise<Bytes> {
	const prefix = enc.encode(`${DOMAIN}\napproval v1\n`);
	return new Uint8Array(await crypto.subtle.digest('SHA-384', concat(prefix, statement)));
}

/** What `begin enrolment` returns. */
export interface EnrolmentChallenge {
	orgId: string;
	userId: string;
	nonce: string;
	rpId: string;
	prfSalt: string;
	credentialIds: string[];
}

/** Enrols: a new key, one touch, the seed wrapped. Returns the finish body. */
export async function enrolApprover(challenge: EnrolmentChallenge, name: string) {
	const { seed, publicKey } = newApproverKey();
	try {
		const statement = enc.encode(
			JSON.stringify({
				kind: 'approver-enrolment',
				orgId: challenge.orgId,
				userId: challenge.userId,
				nonce: challenge.nonce,
				mlDsa87: publicKey
			})
		);
		const digest = await approvalDigest(statement);
		const { assertion, prf } = await touch(
			challenge.rpId,
			challenge.credentialIds,
			digest,
			fromB64url(challenge.prfSalt)
		);
		const wrappedSeed = await wrapSeed(prf, APPROVER_WRAP, assertion.credentialId, seed);
		prf.fill(0);
		return {
			orgId: challenge.orgId,
			name,
			approval: { statement: b64url(statement), assertion, mlDsa87: signApproval(seed, digest) },
			wrappedSeed
		};
	} finally {
		seed.fill(0);
	}
}

/** What approving a script version needs from its approval state. */
export interface ApprovalTarget {
	statementBytes: string;
	digest: string;
	rpId: string;
	prfSalt: string;
	me: { credentialId: string; wrappedSeed: Wrapped };
}

/** Approves: one touch signs the statement and unlocks the seed, which signs it too. */
export async function approveStatement(target: ApprovalTarget) {
	const statement = fromB64url(target.statementBytes);
	const digest = await approvalDigest(statement);
	if (b64url(digest) !== target.digest) throw new Error('The statement and its digest disagree.');
	const { assertion, prf } = await touch(
		target.rpId,
		[target.me.credentialId],
		digest,
		fromB64url(target.prfSalt)
	);
	const seed = await unwrapSeed(prf, APPROVER_WRAP, target.me.wrappedSeed);
	prf.fill(0);
	try {
		return {
			approval: {
				statement: target.statementBytes,
				assertion,
				mlDsa87: signApproval(seed, digest)
			}
		};
	} finally {
		seed.fill(0);
	}
}

/** A passkey's plain assertion over `challenge` (no PRF): any of the
 *  person's passkeys for this site, with user verification. */
export async function passkeyAssert(challenge: Bytes): Promise<Touch['assertion']> {
	const credential = (await navigator.credentials.get({
		publicKey: { challenge, rpId: location.hostname, userVerification: 'required' }
	})) as PublicKeyCredential | null;
	if (!credential) throw new Error('No passkey was used.');
	const response = credential.response as AuthenticatorAssertionResponse;
	return {
		credentialId: b64url(new Uint8Array(credential.rawId)),
		authenticatorData: b64url(new Uint8Array(response.authenticatorData)),
		clientDataJson: b64url(new Uint8Array(response.clientDataJSON)),
		signature: b64url(new Uint8Array(response.signature))
	};
}
