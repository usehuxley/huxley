import { describe, expect, it } from 'vitest';
import { decryptSecret, encryptSecret, looksLikeKey } from '@usehuxley/ui/secret-links';
import { expiryOptions, generatePassword, linkState } from './options.ts';

describe('secret links', () => {
	it('encrypts with a key only the link holds', async () => {
		const data = new Uint8Array([0, 1, 2, 250]);
		const { payload, key } = await encryptSecret({
			text: 'hunter2 🔑',
			file: { name: 'a.bin', type: 'application/octet-stream', data }
		});
		expect(looksLikeKey(key)).toBe(true);
		expect(payload).not.toContain('hunter2');
		const back = await decryptSecret(payload, key);
		expect(back.text).toBe('hunter2 🔑');
		expect(back.file?.name).toBe('a.bin');
		expect([...(back.file?.data ?? [])]).toEqual([...data]);
		const other = await encryptSecret({ text: 'x' });
		await expect(decryptSecret(payload, other.key)).rejects.toThrow();
	});

	it('offers expiry within the limit', () => {
		const options = expiryOptions({ defaultHours: 24, maxDays: 7 });
		expect(options.map((o) => o.value)).toEqual(['1', '4', '24', '72', '168']);
		expect(options.at(-1)?.label).toBe('7 days');
		expect(expiryOptions({ defaultHours: 48, maxDays: 2 }).map((o) => o.label)).toContain('2 days');
	});

	it('makes random passwords', () => {
		const a = generatePassword();
		expect(a).toHaveLength(20);
		expect(a).not.toMatch(/[0O1lI]/);
		expect(generatePassword()).not.toBe(a);
	});

	it('says what became of a link', () => {
		const future = new Date(Date.now() + 60_000).toISOString();
		expect(linkState({ expiresAt: future }).label).toBe('Live');
		expect(linkState({ expiresAt: future, expiredAt: future, expiredReason: 'views' }).label).toBe(
			'Opened'
		);
	});
});
