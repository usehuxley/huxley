import { describe, expect, it } from 'vitest';
import { withParam } from './signin.ts';

describe('withParam', () => {
	it('adds the parameter, keeping the query and fragment', () => {
		expect(withParam('/profile', 'sign_in_again', '1')).toBe('/profile?sign_in_again=1');
		expect(withParam('/passkey-setup?next=%2Ftickets#top', 'sign_in_again', 'failed')).toBe(
			'/passkey-setup?next=%2Ftickets&sign_in_again=failed#top'
		);
	});

	it('replaces a value already there', () => {
		// "Sign In Again" returns to `?sign_in_again=1`; a failure must say so.
		expect(withParam('/profile?sign_in_again=1', 'sign_in_again', 'no-auth-time')).toBe(
			'/profile?sign_in_again=no-auth-time'
		);
	});
});
