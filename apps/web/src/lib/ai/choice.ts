import type { components } from '@usehuxley/api-client';

export type AiUse = components['schemas']['AiUse'];
export type AiChoice = components['schemas']['AiModelChoice'];
export type AiProvider = components['schemas']['AiProviderOption'];
export type AiModel = components['schemas']['AiModel'];

/** A choice from what a form or variable holds; null when it isn't one. */
export function parseChoice(value: unknown): AiChoice | null {
	const v = typeof value === 'string' ? safeJson(value) : value;
	if (!v || typeof v !== 'object' || Array.isArray(v)) return null;
	const o = v as Record<string, unknown>;
	if (typeof o.integration !== 'string' || !o.integration) return null;
	const text = (x: unknown) => (typeof x === 'string' && x.trim() ? x.trim() : null);
	return { integration: o.integration, connection: text(o.connection), model: text(o.model) };
}

function safeJson(text: string): unknown {
	try {
		return JSON.parse(text);
	} catch {
		return null;
	}
}

/** The model a choice uses: its own, else the provider's default for `use`. */
export function modelOf(choice: AiChoice, providers: AiProvider[], use: AiUse): string | null {
	if (choice.model) return choice.model;
	const p = providers.find((x) => x.key === choice.integration)?.profile;
	if (!p) return null;
	return (use === 'embeddings' ? p.defaultEmbeddingModel : p.defaultModel) ?? null;
}

/** How a choice reads: "Anthropic · claude-opus-5-5". */
export function describeChoice(choice: AiChoice, providers: AiProvider[], use: AiUse): string {
	const p = providers.find((x) => x.key === choice.integration);
	const model = modelOf(choice, providers, use);
	return [p?.name ?? choice.integration, model].filter(Boolean).join(' · ');
}
