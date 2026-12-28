// Helpers for Huxley's end-to-end tests (Node only; never imported by an app).
//
// Every staff password sign-in needs a passkey (ADR-124), so tests sign in
// like a person does: password, then passkey.
//
// - API contexts (`signInApi`, `apiAs`) answer with a software passkey made
//   here in Node: a P-256 key whose assertions carry a zero signature counter.
// - Pages (`signInPage`, `pageAs`) use Chromium's virtual authenticator, given
//   a passkey of their own per Playwright worker. Virtual authenticators count
//   signatures, and the server refuses a counter that doesn't go up, so each
//   worker remembers its counter between sign-ins.
//
// A user without a passkey gets them on first sign-in, as the app makes
// people add one. The keys are kept on disk (E2E_PASSKEYS_DIR, or a folder in
// the temp directory) so every worker and test file can use them.

import {
	createHash,
	createHmac,
	createPrivateKey,
	generateKeyPairSync,
	randomBytes,
	sign,
} from "node:crypto";
import {
	mkdirSync,
	readFileSync,
	readdirSync,
	renameSync,
	rmSync,
	writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import {
	expect,
	request,
	type APIRequestContext,
	type APIResponse,
	type Browser,
	type CDPSession,
	type Page,
} from "@playwright/test";

export const ownerEmail = process.env.E2E_EMAIL ?? "";
export const ownerPassword = process.env.E2E_PASSWORD ?? "";
export const apiUrl = process.env.HUXLEY_API_URL ?? "";
/** The staff app's origin, as `auth.public_url` says. */
const appOrigin = process.env.E2E_ORIGIN ?? "http://localhost:4173";
const dir =
	process.env.E2E_PASSKEYS_DIR ?? join(tmpdir(), "huxley-e2e-passkeys");

/** A passkey's private part, as the tests keep it. Binary values in base64url. */
interface Credential {
	id: string;
	/** PKCS#8 DER, base64 (what Chromium's `WebAuthn.addCredential` takes). */
	privateKey: string;
	rpId: string;
	userHandle: string;
}

interface Stored {
	node: Credential;
}

interface WorkerStored {
	credential: Credential;
	signCount: number;
}

// --------------------------------------------------------------- hydration

/**
 * Waits until the app's JavaScript has taken over the page: both apps' root
 * layouts set `data-hydrated` on `<html>` once mounted. Until then a field
 * can be filled, then reset by hydration (a number typed into a field that
 * already had one ends up appended), and a click can do nothing.
 */
export async function hydrated(page: Page): Promise<void> {
	await page.locator("html[data-hydrated]").waitFor({ state: "attached" });
}

/**
 * `page.goto(url)`, then waits until the page is hydrated (see `hydrated`).
 * Use it for every page of the apps; a page the API serves (`/hooks/…`)
 * never hydrates, so it takes a plain `page.goto`.
 */
export async function gotoHydrated(
	page: Page,
	url: string,
	options?: Parameters<Page["goto"]>[1],
): Promise<Awaited<ReturnType<Page["goto"]>>> {
	const response = await page.goto(url, options);
	await hydrated(page);
	return response;
}

/** `page.reload()`, then waits until the page is hydrated again. */
export async function reloadHydrated(
	page: Page,
	options?: Parameters<Page["reload"]>[0],
): Promise<Awaited<ReturnType<Page["reload"]>>> {
	const response = await page.reload(options);
	await hydrated(page);
	return response;
}

/** `page.goBack()`, then waits until the page is hydrated again. */
export async function goBackHydrated(
	page: Page,
	options?: Parameters<Page["goBack"]>[0],
): Promise<Awaited<ReturnType<Page["goBack"]>>> {
	const response = await page.goBack(options);
	await hydrated(page);
	return response;
}

/** `page.goForward()`, then waits until the page is hydrated again. */
export async function goForwardHydrated(
	page: Page,
	options?: Parameters<Page["goForward"]>[0],
): Promise<Awaited<ReturnType<Page["goForward"]>>> {
	const response = await page.goForward(options);
	await hydrated(page);
	return response;
}

// ---------------------------------------------------------------- encoding

const b64url = (bytes: Buffer | string) =>
	Buffer.from(bytes).toString("base64url");
const fromB64url = (text: string) => Buffer.from(text, "base64url");
const sha256 = (data: Buffer | string) =>
	createHash("sha256").update(data).digest();

function u32(n: number): Buffer {
	const b = Buffer.alloc(4);
	b.writeUInt32BE(n);
	return b;
}

function u16(n: number): Buffer {
	const b = Buffer.alloc(2);
	b.writeUInt16BE(n);
	return b;
}

/** The little CBOR WebAuthn needs: integers, byte and text strings, maps. */
function cbor(value: unknown): Buffer {
	const head = (major: number, length: number): Buffer => {
		if (length < 24) return Buffer.from([(major << 5) | length]);
		if (length < 0x100) return Buffer.from([(major << 5) | 24, length]);
		if (length < 0x10000)
			return Buffer.concat([Buffer.from([(major << 5) | 25]), u16(length)]);
		return Buffer.concat([Buffer.from([(major << 5) | 26]), u32(length)]);
	};
	if (typeof value === "number") {
		return value >= 0 ? head(0, value) : head(1, -1 - value);
	}
	if (Buffer.isBuffer(value))
		return Buffer.concat([head(2, value.length), value]);
	if (typeof value === "string") {
		const bytes = Buffer.from(value, "utf8");
		return Buffer.concat([head(3, bytes.length), bytes]);
	}
	if (value instanceof Map) {
		const parts = [head(5, value.size)];
		for (const [k, v] of value) parts.push(cbor(k), cbor(v));
		return Buffer.concat(parts);
	}
	throw new Error(`can't encode ${typeof value} as CBOR`);
}

// ------------------------------------------------------------ the "device"

type PublicKeyOptions = {
	publicKey: {
		challenge: string;
		rp?: { id: string };
		rpId?: string;
		user?: { id: string };
	};
};

/** Creates a passkey for registration `options`; returns what the browser
 * would send and what to keep. */
function create(options: PublicKeyOptions): {
	response: unknown;
	credential: Credential;
} {
	const pk = options.publicKey;
	const rpId = pk.rp?.id ?? new URL(appOrigin).hostname;
	const { privateKey, publicKey } = generateKeyPairSync("ec", {
		namedCurve: "P-256",
	});
	const jwk = publicKey.export({ format: "jwk" });
	const id = randomBytes(16);
	const cose = cbor(
		new Map<number, unknown>([
			[1, 2],
			[3, -7],
			[-1, 1],
			[-2, fromB64url(jwk.x!)],
			[-3, fromB64url(jwk.y!)],
		]),
	);
	const authData = Buffer.concat([
		sha256(rpId),
		Buffer.from([0x45]), // user present, user verified, attested credential data
		u32(0),
		Buffer.alloc(16), // AAGUID
		u16(id.length),
		id,
		cose,
	]);
	const attestationObject = cbor(
		new Map<string, unknown>([
			["fmt", "none"],
			["attStmt", new Map()],
			["authData", authData],
		]),
	);
	const clientData = JSON.stringify({
		type: "webauthn.create",
		challenge: pk.challenge,
		origin: appOrigin,
		crossOrigin: false,
	});
	return {
		response: {
			id: b64url(id),
			rawId: b64url(id),
			type: "public-key",
			response: {
				attestationObject: b64url(attestationObject),
				clientDataJSON: b64url(clientData),
				transports: ["internal"],
			},
			extensions: {},
		},
		credential: {
			id: b64url(id),
			privateKey: privateKey
				.export({ format: "der", type: "pkcs8" })
				.toString("base64"),
			rpId,
			userHandle: pk.user?.id ?? "",
		},
	};
}

/** Signs authentication `options` with `credential` (signature counter 0). */
function assert(options: PublicKeyOptions, credential: Credential): unknown {
	const authData = Buffer.concat([
		sha256(credential.rpId),
		Buffer.from([0x05]),
		u32(0),
	]);
	const clientData = JSON.stringify({
		type: "webauthn.get",
		challenge: options.publicKey.challenge,
		origin: appOrigin,
		crossOrigin: false,
	});
	const key = createPrivateKey({
		key: Buffer.from(credential.privateKey, "base64"),
		format: "der",
		type: "pkcs8",
	});
	const signature = sign(
		"sha256",
		Buffer.concat([authData, sha256(clientData)]),
		key,
	);
	return {
		id: credential.id,
		rawId: credential.id,
		type: "public-key",
		response: {
			authenticatorData: b64url(authData),
			clientDataJSON: b64url(clientData),
			signature: b64url(signature),
			userHandle: credential.userHandle,
		},
		extensions: {},
	};
}

// ----------------------------------------------------------------- storage

function fileKey(email: string): string {
	return createHash("sha256")
		.update(`${apiUrl}\n${email.toLowerCase()}`)
		.digest("hex")
		.slice(0, 32);
}

function load<T>(name: string): T | null {
	try {
		return JSON.parse(readFileSync(join(dir, `${name}.json`), "utf8")) as T;
	} catch {
		return null;
	}
}

function save(name: string, value: unknown) {
	mkdirSync(dir, { recursive: true });
	const temp = join(
		dir,
		`${name}.${process.pid}.${randomBytes(4).toString("hex")}.tmp`,
	);
	writeFileSync(temp, JSON.stringify(value));
	renameSync(temp, join(dir, `${name}.json`));
}

/** Forgets the browsers' passkeys for `email` (the server no longer has them). */
function forgetBrowsers(email: string) {
	const prefix = `${fileKey(email)}-w`;
	let names: string[] = [];
	try {
		names = readdirSync(dir);
	} catch {
		return;
	}
	for (const name of names) {
		if (name.startsWith(prefix)) rmSync(join(dir, name), { force: true });
	}
}

// --------------------------------------------------------------- sign-in

function given(value: string | undefined, what: string): string {
	if (!value)
		throw new Error(
			`no ${what} to sign in with (set E2E_EMAIL and E2E_PASSWORD)`,
		);
	return value;
}

async function ok(response: APIResponse, what: string): Promise<APIResponse> {
	expect(
		response.ok(),
		`${what}: ${response.status()} ${await response.text()}`,
	).toBe(true);
	return response;
}

/** Adds a software passkey to the signed-in session's user. */
async function register(
	api: APIRequestContext,
	password: string,
	name: string,
): Promise<Credential> {
	const start = await ok(
		await api.post("/api/v1/auth/passkeys/options", { data: { password } }),
		"passkey options",
	);
	const { ceremony, options } = (await start.json()) as {
		ceremony: string;
		options: PublicKeyOptions;
	};
	const made = create(options);
	await ok(
		await api.post("/api/v1/auth/passkeys", {
			data: { ceremony, name, credential: made.response },
		}),
		"adding a passkey",
	);
	return made.credential;
}

/**
 * Signs `api` in as `email`: the password, then a passkey. A user without a
 * passkey gets one first. Returns the password step's response when the
 * password is refused, otherwise the final step's.
 */
export async function signInApi(
	api: APIRequestContext,
	maybeEmail: string | undefined,
	maybePassword: string | undefined,
): Promise<APIResponse> {
	const email = given(maybeEmail, "email");
	const password = given(maybePassword, "password");
	const login = await api.post("/api/v1/auth/login", {
		data: { email, password },
	});
	if (!login.ok()) return login;
	const body = (await login.json()) as { status: string; challenge?: string };
	if (body.status === "mfaRequired") {
		const stored = load<Stored>(fileKey(email));
		if (!stored) {
			throw new Error(
				`${email} has a passkey these tests don't know. Reset the e2e database, or set E2E_PASSKEYS_DIR to where the keys are.`,
			);
		}
		const start = await ok(
			await api.post("/api/v1/auth/login/mfa/passkey", {
				data: { challenge: body.challenge },
			}),
			"passkey challenge",
		);
		const { ceremony, options } = (await start.json()) as {
			ceremony: string;
			options: PublicKeyOptions;
		};
		return api.post("/api/v1/auth/login/mfa", {
			data: {
				challenge: body.challenge,
				passkey: { ceremony, credential: assert(options, stored.node) },
			},
		});
	}
	// No passkey yet: this session can only add one.
	const node = await register(api, password, "Test (API)");
	save(fileKey(email), { node } satisfies Stored);
	forgetBrowsers(email);
	return login;
}

/** A new API context signed in as `email` (the owner by default). */
export async function apiAs(
	email: string | undefined = ownerEmail,
	password: string | undefined = ownerPassword,
): Promise<APIRequestContext> {
	const api = await request.newContext({
		baseURL: apiUrl,
		extraHTTPHeaders: { "x-requested-with": "huxley" },
	});
	await ok(await signInApi(api, email, password), `signing in as ${email}`);
	return api;
}

const authenticators = new WeakMap<Page, { cdp: CDPSession; id: string }>();

/** The page's virtual authenticator, added the first time. */
async function authenticator(page: Page) {
	const known = authenticators.get(page);
	if (known) return known;
	const cdp = await page.context().newCDPSession(page);
	await cdp.send("WebAuthn.enable");
	const { authenticatorId } = await cdp.send(
		"WebAuthn.addVirtualAuthenticator",
		{
			options: {
				protocol: "ctap2",
				transport: "internal",
				hasResidentKey: true,
				hasUserVerification: true,
				isUserVerified: true,
				automaticPresenceSimulation: true,
			},
		},
	);
	const made = { cdp, id: authenticatorId };
	authenticators.set(page, made);
	return made;
}

/**
 * Signs `page` in through the sign-in page as `email` (the owner by
 * default): the password, then "Use a passkey". `path` is where to start,
 * e.g. `/login?next=/tickets`.
 */
export async function signInPage(
	page: Page,
	maybeEmail: string | undefined = ownerEmail,
	maybePassword: string | undefined = ownerPassword,
	path = "/login",
): Promise<void> {
	const email = given(maybeEmail, "email");
	const password = given(maybePassword, "password");
	// The user's passkeys, and one for this worker's browsers.
	const api = await apiAs(email, password);
	const worker = `${fileKey(email)}-w${process.env.TEST_WORKER_INDEX ?? "0"}`;
	let mine = load<WorkerStored>(worker);
	if (!mine) {
		mine = {
			credential: await register(api, password, "Test (browser)"),
			signCount: 0,
		};
		save(worker, mine);
	}
	await api.dispose();

	const { cdp, id } = await authenticator(page);
	const credentialId = fromB64url(mine.credential.id).toString("base64");
	await cdp
		.send("WebAuthn.removeCredential", { authenticatorId: id, credentialId })
		.catch(() => {});
	await cdp.send("WebAuthn.addCredential", {
		authenticatorId: id,
		credential: {
			credentialId,
			isResidentCredential: true,
			rpId: mine.credential.rpId,
			privateKey: mine.credential.privateKey,
			userHandle: fromB64url(mine.credential.userHandle).toString("base64"),
			signCount: mine.signCount,
		},
	});

	// A session the page already has would skip the sign-in form.
	await page.context().clearCookies({ name: "hx_session" });
	await gotoHydrated(page, path);
	await page.getByLabel("Email").fill(email);
	await page.getByLabel("Password").fill(password);
	await page.getByRole("button", { name: "Sign In", exact: true }).click();
	await page.getByRole("button", { name: "Use a Passkey" }).click();
	await page.waitForURL((url) => !url.pathname.startsWith("/login"));

	const { credentials } = await cdp.send("WebAuthn.getCredentials", {
		authenticatorId: id,
	});
	const used = credentials.find((c) => c.credentialId === credentialId);
	save(worker, { ...mine, signCount: used?.signCount ?? mine.signCount + 1 });
}

/** A new browser context and page, signed in as `email` (the owner by default). */
export async function pageAs(
	browser: Browser,
	email: string | undefined = ownerEmail,
	password: string | undefined = ownerPassword,
): Promise<Page> {
	const context = await browser.newContext();
	const page = await context.newPage();
	await signInPage(page, email, password);
	return page;
}

// ------------------------------------------------------------------ portal

interface PortalTotp {
	secret: string;
	lastStep: number;
	recoveryCodes: string[];
}

function base32Decode(text: string): Buffer {
	const alphabet = "ABCDEFGHIJKLMNOPQRSTUVWXYZ234567";
	let bits = 0;
	let value = 0;
	const out: number[] = [];
	for (const char of text.replace(/[\s=]/g, "")) {
		value = (value << 5) | alphabet.indexOf(char);
		bits += 5;
		if (bits >= 8) {
			bits -= 8;
			out.push((value >>> bits) & 0xff);
		}
	}
	return Buffer.from(out);
}

/** RFC 6238 code for a 30-second time step. */
export function totpAt(secret: Buffer, step: number): string {
	const counter = Buffer.alloc(8);
	counter.writeBigUInt64BE(BigInt(step));
	const digest = createHmac("sha1", secret).update(counter).digest();
	const offset = digest[digest.length - 1] & 0x0f;
	const binary = digest.readUInt32BE(offset) & 0x7fffffff;
	return String(binary % 1_000_000).padStart(6, "0");
}

const nowStep = () => Math.floor(Date.now() / 30000);
const portalKey = (email: string) => `portal-${fileKey(email)}`;

/** The next code for `email`'s authenticator: an unused step near now, else
 * a recovery code (a step's code works once). */
function portalCode(email: string): string {
	const held = load<PortalTotp>(portalKey(email));
	if (!held) throw new Error(`no authenticator is known for ${email}`);
	const step = Math.max(nowStep() - 1, held.lastStep + 1);
	if (step <= nowStep() + 1) {
		save(portalKey(email), { ...held, lastStep: step });
		return totpAt(base32Decode(held.secret), step);
	}
	const code = held.recoveryCodes.pop();
	if (!code) throw new Error(`${email} signed in to the portal too often`);
	save(portalKey(email), held);
	return code;
}

/**
 * Signs a contact in to the portal with an emailed link (`link`, for
 * `email`), then the second step ADR-124 requires: the first time, an
 * authenticator app is set up; after that, its code is entered. Ends on the
 * portal's home page.
 */
export async function portalLinkIn(
	page: Page,
	link: URL | string,
	email: string,
) {
	const url = typeof link === "string" ? new URL(link) : link;
	await gotoHydrated(page, url.pathname + url.search);
	await page.getByRole("button", { name: "Sign In" }).click();
	await page.waitForURL((u) => u.pathname !== "/auth/link");
	await hydrated(page);
	const path = new URL(page.url()).pathname;
	if (path === "/auth/code") {
		await page.getByLabel("Code", { exact: true }).fill(portalCode(email));
		await page.getByRole("button", { name: "Sign In" }).click();
		await page.waitForURL((u) => u.pathname !== "/auth/code");
		await hydrated(page);
	} else if (path === "/profile/security") {
		await page
			.getByRole("button", { name: "Set up an Authenticator App" })
			.click();
		const secret = (await page.locator("code").first().innerText()).replace(
			/\s/g,
			"",
		);
		const step = nowStep();
		await page
			.getByLabel("Code from the app")
			.fill(totpAt(base32Decode(secret), step));
		await page.getByRole("button", { name: "Turn On" }).click();
		const list = page.getByRole("list", { name: "Recovery Codes" });
		await list.waitFor();
		const recoveryCodes = (await list.locator("li").allInnerTexts()).map((c) =>
			c.trim(),
		);
		save(portalKey(email), {
			secret,
			lastStep: step,
			recoveryCodes,
		} satisfies PortalTotp);
		await gotoHydrated(page, "/");
	}
}

/** What an AI provider set up by `useAi` is for (ADR-140). */
export type AiUse = "chat" | "embeddings" | "workflows";

/**
 * Sets up an AI provider at `orgId` (ADR-140): an AI provider integration
 * with its key (a shared connection), then chooses it for each use:
 * Settings → AI's chat or embeddings, and the `ai_model` variable that
 * workflow AI steps use. The integration's key is unique per call.
 */
export async function useAi(
	api: APIRequestContext,
	options: {
		orgId: string;
		provider:
			| "anthropic"
			| "openai"
			| "azure_openai"
			| "gemini"
			| "voyage"
			| "openai_compatible";
		url: string;
		apiKey?: string;
		model?: string;
		/** The integration's name (default: the provider's). */
		name?: string;
		uses: AiUse[];
	},
): Promise<{ integration: string; connection: string }> {
	const key = `ai-${randomBytes(4).toString("hex")}`;
	const made = await api.post("/api/v1/integrations/ai", {
		data: {
			orgId: options.orgId,
			provider: options.provider,
			title: options.name ?? null,
			url: options.url,
			key,
			apiKey: options.apiKey ?? null,
			// A server without a key still gets a connection.
			connection: options.apiKey ? null : {},
		},
	});
	if (made.status() !== 201) {
		throw new Error(
			`adding the AI provider: ${made.status()} ${await made.text()}`,
		);
	}
	const body = (await made.json()) as {
		integration: { key: string };
		connection: { key: string };
	};
	const choice = {
		integration: body.integration.key,
		model: options.model ?? null,
	};
	for (const use of options.uses) {
		const set =
			use === "workflows"
				? await api.put(`/api/v1/orgs/${options.orgId}/variables/ai_model`, {
						data: { type: "ai_model", value: choice, locked: false },
					})
				: await api.put("/api/v1/ai/settings", {
						data: { orgId: options.orgId, use, choice },
					});
		if (!set.ok()) {
			throw new Error(
				`choosing it for ${use}: ${set.status()} ${await set.text()}`,
			);
		}
	}
	return { integration: body.integration.key, connection: body.connection.key };
}
