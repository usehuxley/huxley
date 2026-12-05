/**
 * Orders two pack versions like the server does: `major.minor.patch`
 * numerically, then a `-pre` part (which comes before the release).
 * What doesn't parse compares as text. Negative: `a` is older.
 */
export function compareVersions(a: string, b: string): number {
	const parts = (v: string): [number[], string | null] | null => {
		const [core, pre] = v.trim().split(/-(.*)/s);
		const numbers = core
			.split('+')[0]
			.split('.')
			.map((n) => (/^\d+$/.test(n) ? Number(n) : NaN));
		return numbers.some(Number.isNaN) ? null : [numbers, pre ?? null];
	};
	const pa = parts(a);
	const pb = parts(b);
	if (!pa || !pb) return a.localeCompare(b);
	for (let i = 0; i < Math.max(pa[0].length, pb[0].length); i++) {
		const d = (pa[0][i] ?? 0) - (pb[0][i] ?? 0);
		if (d !== 0) return d;
	}
	if (pa[1] === pb[1]) return 0;
	if (pa[1] === null) return 1;
	if (pb[1] === null) return -1;
	return pa[1].localeCompare(pb[1]);
}

/** The newest of some versions (none: undefined). */
export function newest(versions: (string | undefined | null)[]): string | undefined {
	return versions
		.filter((v): v is string => !!v)
		.reduce<string | undefined>(
			(best, v) => (!best || compareVersions(v, best) > 0 ? v : best),
			undefined
		);
}
