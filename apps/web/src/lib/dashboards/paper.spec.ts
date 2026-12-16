import { describe, expect, it } from 'vitest';
import { paperFor } from './paper.ts';

describe('paperFor', () => {
	it('picks Letter where it is the norm and A4 elsewhere', () => {
		expect(paperFor('en-US,en;q=0.9')).toBe('letter');
		expect(paperFor('fr-CA')).toBe('letter');
		expect(paperFor('en-GB,en;q=0.9')).toBe('a4');
		expect(paperFor('pl')).toBe('a4');
		expect(paperFor(null)).toBe('a4');
	});
});
