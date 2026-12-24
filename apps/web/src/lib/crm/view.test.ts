import { describe, expect, it } from 'vitest';
import { companyViewKey, initials } from './view.ts';

describe('company list view', () => {
	it('keeps one preference per list', () => {
		expect(companyViewKey('client')).toBe('clients.view');
		expect(companyViewKey('provider')).toBe('providers.view');
	});

	it('makes initials from the first two words', () => {
		expect(initials('Acme Widgets Ltd')).toBe('AW');
		expect(initials('northwind')).toBe('NO');
		expect(initials('Smith & Jones')).toBe('SJ');
		expect(initials('  ')).toBe('?');
	});
});
