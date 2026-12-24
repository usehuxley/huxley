import { describe, expect, it } from 'vitest';
import { arrange, normalizePrefs, voiceOf } from './conversation';

describe('voiceOf', () => {
	it('tells clients, technicians and internal notes apart', () => {
		expect(voiceOf({ kind: 'public', authorUserId: null })).toBe('client');
		expect(voiceOf({ kind: 'public', authorUserId: 'u1' })).toBe('technician');
		expect(voiceOf({ kind: 'internal', authorUserId: 'u1' })).toBe('internal');
		expect(voiceOf({ kind: 'resolution', authorUserId: 'u1' })).toBe('resolution');
	});
});

describe('normalizePrefs', () => {
	it('is oldest first unless newest is saved', () => {
		expect(normalizePrefs(null)).toEqual({ order: 'oldest' });
		expect(normalizePrefs({ order: 'sideways' })).toEqual({ order: 'oldest' });
		expect(normalizePrefs({ order: 'newest' })).toEqual({ order: 'newest' });
	});
});

describe('arrange', () => {
	const entries = [
		{ at: '2026-01-02T00:00:00Z', message: true, id: 'b' },
		{ at: '2026-01-01T00:00:00Z', message: false, id: 'a' },
		{ at: '2026-01-03T00:00:00Z', message: false, id: 'c' }
	];
	const ids = (list: { id: string }[]) => list.map((e) => e.id);

	it('sorts either way', () => {
		expect(ids(arrange(entries, 'oldest'))).toEqual(['a', 'b', 'c']);
		expect(ids(arrange(entries, 'newest'))).toEqual(['c', 'b', 'a']);
	});

	it('shows only messages or only activity', () => {
		expect(ids(arrange(entries, 'oldest', 'messages'))).toEqual(['b']);
		expect(ids(arrange(entries, 'newest', 'activity'))).toEqual(['c', 'a']);
	});

	it('leaves the input alone', () => {
		arrange(entries, 'newest');
		expect(ids(entries)).toEqual(['b', 'a', 'c']);
	});
});
