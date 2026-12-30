import { describe, expect, it } from 'vitest';
import { webLine, webLines, webPages } from './web.ts';

describe('web pages', () => {
	it('reads them from services, ignoring anything else', () => {
		expect(webPages(null)).toEqual([]);
		expect(webPages({ http: 'x' })).toEqual([]);
		expect(webPages({ http: [{ port: 80 }, null, 3] })).toEqual([{ port: 80 }]);
	});

	it('says what each one showed', () => {
		expect(webLine({ port: 443, title: 'Router', server: 'nginx' })).toBe(':443 "Router"');
		expect(webLine({ port: 80, server: 'lighttpd' })).toBe(':80 lighttpd');
		expect(webLine({ port: 443, legacyTls: true })).toBe(':443 (legacy TLS only)');
		expect(
			webLine({ port: 80, title: 'Moved', url: 'https://192.168.1.20/', legacyTls: true })
		).toBe(':80 "Moved" → https://192.168.1.20/ (legacy TLS only)');
		expect(webLine({ port: 80, title: 'UniFi', url: 'https://192.168.1.5:8443/' })).toBe(
			':80 "UniFi" → https://192.168.1.5:8443/'
		);
	});

	it('names the address only when the pages are on several', () => {
		const one = {
			http: [
				{ ip: '192.168.1.20', port: 80, title: 'Router' },
				{ ip: '192.168.1.20', port: 443, legacyTls: true }
			]
		};
		expect(webLines(one)).toEqual([':80 "Router"', ':443 (legacy TLS only)']);
		const two = {
			http: [
				{ ip: '192.168.1.20', port: 80, title: 'Router' },
				{ ip: 'fd00::20', port: 443, server: 'nginx' }
			]
		};
		expect(webLines(two)).toEqual(['192.168.1.20:80 "Router"', '[fd00::20]:443 nginx']);
	});
});
