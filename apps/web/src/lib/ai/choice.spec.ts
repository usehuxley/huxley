import { describe, expect, it } from 'vitest';
import { describeChoice, modelOf, parseChoice, type AiProvider } from './choice.ts';
import { STEPS } from '#lib/workflows/editor/catalog.ts';

const anthropic = {
	id: '1',
	orgId: 'o',
	key: 'anthropic',
	name: 'Anthropic',
	profile: { provider: 'anthropic', models: [], defaultModel: 'claude-opus-5-5' },
	connections: []
} as unknown as AiProvider;

describe('AI model choices', () => {
	it('reads choices from forms and variables', () => {
		expect(parseChoice('{"integration":"openai","model":" gpt-5 "}')).toEqual({
			integration: 'openai',
			connection: null,
			model: 'gpt-5'
		});
		expect(parseChoice({ integration: 'anthropic' })?.integration).toBe('anthropic');
		expect(parseChoice('')).toBeNull();
		expect(parseChoice('{"model":"x"}')).toBeNull();
		expect(parseChoice([])).toBeNull();
	});

	it('falls back to the provider default model', () => {
		const choice = { integration: 'anthropic', connection: null, model: null };
		expect(modelOf(choice, [anthropic], 'chat')).toBe('claude-opus-5-5');
		expect(describeChoice(choice, [anthropic], 'chat')).toBe('Anthropic · claude-opus-5-5');
		expect(describeChoice({ ...choice, integration: 'gone' }, [anthropic], 'chat')).toBe('gone');
	});

	it('gives every AI step the AI model picker', () => {
		for (const type of ['ai.prompt', 'ai.classify', 'ai.extract', 'core.expense.read_receipt']) {
			const spec = STEPS.find((s) => s.type === type);
			expect(
				spec?.fields.some((f) => f.kind === 'aiModel'),
				type
			).toBe(true);
			expect(
				spec?.fields.some((f) => f.path === 'with.model'),
				type
			).toBe(false);
		}
	});
});
