import type { components } from '@usehuxley/api-client';

export type Overview = components['schemas']['VariablesOverview'];
export type Resolved = components['schemas']['ResolvedVariable'];
export type UsedBy = components['schemas']['UsedBy'];
export type Kind = Resolved['type'];

/** How each type of variable is named. */
export const KIND_LABEL: Record<Kind, string> = {
	string: 'Text',
	number: 'Number',
	bool: 'Yes / No',
	json: 'JSON',
	secret: 'Secret',
	ai_model: 'AI Model'
};

/** Where an organization's value of a variable comes from. */
export type Where = 'here' | 'override' | 'inherited' | 'locked' | 'unset';

export function where(v: Resolved | undefined): Where {
	if (!v) return 'unset';
	if (v.lockedBy) return 'locked';
	if (v.setHere) return v.overrides ? 'override' : 'here';
	return 'inherited';
}

/** One variable as the page lists it for an organization. */
export interface Row {
	key: string;
	/** Unknown for a variable workflows read that isn't set anywhere here. */
	kind: Kind | null;
	namespace: 'vars' | 'secrets';
	description: string | null;
	/** In effect at the organization (none: not set for it). */
	at: Resolved | undefined;
	/** Organizations below that set their own value. */
	setBelow: string[];
	usedBy: UsedBy[];
}

export const reference = (r: Pick<Row, 'namespace' | 'key'>) => `${r.namespace}.${r.key}`;

/** The variables to list for the overview's organization (its first). */
export function rows(overview: Overview): Row[] {
	const [self, ...below] = overview.orgs;
	const out = new Map<string, Row>();
	const usage = new Map(overview.usage.map((u) => [`${u.namespace}.${u.key}`, u.workflows]));
	const add = (key: string, kind: Kind | null, description: string | null | undefined) => {
		const namespace = kind === 'secret' ? 'secrets' : 'vars';
		const row = out.get(key) ?? {
			key,
			kind,
			namespace,
			description: description ?? null,
			at: undefined,
			setBelow: [],
			usedBy: []
		};
		row.kind ??= kind;
		row.description ??= description ?? null;
		out.set(key, row);
		return row;
	};
	for (const v of self?.variables ?? []) add(v.key, v.type, v.description).at = v;
	for (const org of below) {
		for (const v of org.variables) {
			if (v.setHere) add(v.key, v.type, v.description).setBelow.push(org.orgId);
		}
	}
	for (const u of overview.usage) {
		if (!out.has(u.key)) add(u.key, u.namespace === 'secrets' ? 'secret' : null, null);
	}
	for (const row of out.values()) {
		row.namespace = row.kind === 'secret' ? 'secrets' : 'vars';
		row.usedBy = usage.get(reference(row)) ?? [];
	}
	return [...out.values()].sort(
		(a, b) =>
			Number(a.kind === 'secret') - Number(b.kind === 'secret') || a.key.localeCompare(b.key)
	);
}

/** Read by a workflow but not set for the organization, nor below it. */
export const missing = (r: Row) => !r.at && r.usedBy.length > 0 && r.setBelow.length === 0;

export type Tab = 'all' | 'here' | 'inherited' | 'overridden' | 'missing' | 'secrets';

export function inTab(r: Row, tab: Tab): boolean {
	switch (tab) {
		case 'all':
			return true;
		case 'here':
			return !!r.at?.setHere;
		case 'inherited':
			return !!r.at && !r.at.setHere;
		case 'overridden':
			return !!r.at?.overrides || (!!r.at?.setHere && !r.at.lockedHere && r.setBelow.length > 0);
		case 'missing':
			return missing(r);
		case 'secrets':
			return r.kind === 'secret';
	}
}

/** A value in a few characters: secrets masked, Yes / No, JSON as text. */
export function short(v: Resolved | undefined): string {
	if (!v) return '';
	if (v.type === 'secret') return '••••••••';
	if (v.type === 'bool') return v.value === true ? 'Yes' : 'No';
	if (v.type === 'json') return JSON.stringify(v.value);
	if (v.type === 'ai_model') return aiModel(v.value);
	return text(v.value);
}

/** A plain value as text: strings as they are, anything else as JSON. */
export function text(value: unknown): string {
	if (value === undefined || value === null) return '';
	return typeof value === 'string' ? value : JSON.stringify(value);
}

/** An AI model choice as "integration · model" (or its connection). */
export function aiModel(value: unknown): string {
	if (!value || typeof value !== 'object') return text(value);
	const v = value as { integration?: unknown; connection?: unknown; model?: unknown };
	return [v.integration, v.model ?? 'its default', v.connection ? `via ${text(v.connection)}` : '']
		.filter(Boolean)
		.map(text)
		.join(' · ');
}
