import { describe, expect, it } from 'vitest';
import { defaultLayout, mergeOrder, moveBefore, normalize, swap, toggled } from './layout';

describe('ticket layout', () => {
	it('defaults when nothing is saved, or something odd is', () => {
		expect(normalize(null)).toEqual(defaultLayout());
		expect(normalize('nope')).toEqual(defaultLayout());
		expect(normalize({ sidebar: 3, hidden: [1, 'x'] })).toEqual(defaultLayout());
	});

	it('keeps the saved order, drops stale ids and places new ones by default', () => {
		const defaults = ['a', 'b', 'c', 'd'];
		expect(mergeOrder(['c', 'a', 'gone', 'a', 'b', 'd'], defaults)).toEqual(['c', 'a', 'b', 'd']);
		// "b" and "d" are new: each goes after what precedes it by default.
		expect(mergeOrder(['c', 'a'], defaults)).toEqual(['c', 'd', 'a', 'b']);
		// A new first section goes first.
		expect(mergeOrder(['b', 'c', 'd'], defaults)).toEqual(['a', 'b', 'c', 'd']);
		expect(mergeOrder([], defaults)).toEqual(defaults);
	});

	it('never hides the conversation and only collapses side panel sections', () => {
		const l = normalize({ hidden: ['conversation', 'sla', 'sla'], collapsed: ['time', 'parts'] });
		expect(l.hidden).toEqual(['sla']);
		expect(l.collapsed).toEqual(['time']);
	});

	it('moves sections', () => {
		expect(swap(['a', 'b', 'c'], 'a', 'c')).toEqual(['c', 'b', 'a']);
		expect(moveBefore(['a', 'b', 'c'], 'c', 'a')).toEqual(['c', 'a', 'b']);
		expect(moveBefore(['a', 'b', 'c'], 'a', null)).toEqual(['b', 'c', 'a']);
		expect(moveBefore(['a', 'b', 'c'], 'a', 'a')).toEqual(['a', 'b', 'c']);
		expect(toggled(['a'], 'b', true)).toEqual(['a', 'b']);
		expect(toggled(['a', 'b'], 'a', false)).toEqual(['b']);
	});
});
