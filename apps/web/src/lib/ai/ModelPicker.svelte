<script lang="ts">
	import { Button, Field, Input, Select } from '@usehuxley/ui';
	import { RefreshCw } from '@lucide/svelte';
	import { resolve } from '$app/paths';
	import { SvelteURLSearchParams } from 'svelte/reactivity';
	import type { AiChoice, AiModel, AiProvider, AiUse } from './choice.ts';

	/**
	 * Choose an AI provider integration, optionally one of its connections,
	 * and a model (ADR-140). The choice goes in a hidden input named `name`
	 * as JSON, and is bindable.
	 */
	let {
		value = $bindable(null),
		providers,
		orgId,
		use = 'chat',
		name,
		id = 'ai',
		allowEmpty = false,
		emptyLabel = 'None',
		canRefresh = true,
		onchange
	}: {
		value?: AiChoice | null;
		/** The AI providers the organization can use. */
		providers: AiProvider[];
		orgId: string;
		use?: AiUse;
		/** The hidden input's name; none: no input. */
		name?: string;
		id?: string;
		/** Offer no provider at all (e.g. "use the workflow default"). */
		allowEmpty?: boolean;
		emptyLabel?: string;
		/** May ask the provider for its models now. */
		canRefresh?: boolean;
		onchange?: (choice: AiChoice | null) => void;
	} = $props();

	/** (The caller lists only those that can do `use`.) */
	let usable = $derived(providers);
	let provider = $derived(usable.find((p) => p.key === value?.integration));
	let defaultModel = $derived(
		provider
			? ((use === 'embeddings'
					? provider.profile.defaultEmbeddingModel
					: provider.profile.defaultModel) ?? null)
			: null
	);
	let providerOptions = $derived([
		...(allowEmpty ? [{ value: '', label: emptyLabel }] : []),
		...usable.map((p) => ({ value: p.key, label: p.name })),
		// A key that isn't here (yet): keep it, so saving doesn't lose it.
		...(value?.integration && !usable.some((p) => p.key === value?.integration)
			? [{ value: value.integration, label: `${value.integration} (not found)` }]
			: [])
	]);
	let connectionOptions = $derived([
		{ value: '', label: 'The nearest one' },
		...(provider?.connections ?? []).map((c) => ({
			value: c.key,
			label: c.shared && c.orgId !== orgId ? `${c.name} (shared)` : c.name
		}))
	]);

	let listed: AiModel[] = $state([]);
	let listedFor = $state('');
	let fetchedAt: string | null = $state(null);
	let problem: string | null = $state(null);
	let loading = $state(false);
	let models = $derived.by(() => {
		const all = [...listed, ...(provider?.profile.models ?? [])].filter((m) => m.use === use);
		return all.filter((m, i) => all.findIndex((x) => x.id === m.id) === i);
	});

	async function load(refresh: boolean) {
		const integration = value?.integration;
		if (!integration) return;
		loading = true;
		problem = null;
		const query = new SvelteURLSearchParams({ orgId, integration, refresh: String(refresh) });
		if (value?.connection) query.set('connection', value.connection);
		try {
			const res = await fetch(`${resolve('/(app)/ai/models')}?${query}`);
			const body = (await res.json()) as {
				models: AiModel[];
				fetchedAt: string | null;
				error: string | null;
			};
			listed = body.models;
			fetchedAt = body.fetchedAt;
			problem = body.error;
			listedFor = `${integration}/${value?.connection ?? ''}`;
		} catch {
			problem = 'Could not list the models.';
		} finally {
			loading = false;
		}
	}

	$effect(() => {
		const key = `${value?.integration ?? ''}/${value?.connection ?? ''}`;
		if (value?.integration && key !== listedFor && !loading) void load(false);
	});

	function set(next: AiChoice | null) {
		value = next;
		onchange?.(next);
	}
	const text = (v: string) => v.trim() || null;
</script>

<div class="grid gap-3 sm:grid-cols-3" data-testid="{id}-picker">
	<Field label="AI Provider" for="{id}-integration">
		<Select
			id="{id}-integration"
			options={providerOptions}
			value={value?.integration ?? ''}
			placeholder={allowEmpty
				? undefined
				: usable.length
					? value?.integration
						? undefined
						: 'Choose a provider'
					: 'None set up yet'}
			onchange={(e: Event & { currentTarget: HTMLSelectElement }) => {
				const key = e.currentTarget.value;
				set(key ? { integration: key, connection: null, model: null } : null);
			}}
		/>
	</Field>
	{#if value?.integration}
		<Field label="Connection" for="{id}-connection" hint="Whose key it uses">
			<Select
				id="{id}-connection"
				options={connectionOptions}
				value={value.connection ?? ''}
				onchange={(e: Event & { currentTarget: HTMLSelectElement }) =>
					value && set({ ...value, connection: text(e.currentTarget.value), model: value.model })}
			/>
		</Field>
		<Field
			label="Model"
			for="{id}-model"
			hint={defaultModel ? `Default: ${defaultModel}` : 'Required'}
		>
			<div class="flex gap-1">
				<Input
					id="{id}-model"
					list="{id}-models"
					value={value.model ?? ''}
					placeholder={defaultModel ?? ''}
					maxlength={200}
					autocomplete="off"
					oninput={(e: Event & { currentTarget: HTMLInputElement }) =>
						value && set({ ...value, model: text(e.currentTarget.value) })}
				/>
				{#if canRefresh}
					<Button
						variant="ghost"
						size="sm"
						type="button"
						aria-label="Refresh Models"
						title={fetchedAt
							? `Listed ${new Date(fetchedAt).toLocaleString()}: ask the provider again`
							: 'Ask the provider for its models'}
						disabled={loading}
						onclick={() => load(true)}
					>
						<RefreshCw size={14} />
					</Button>
				{/if}
			</div>
			<datalist id="{id}-models">
				{#each models as m (m.id)}
					<option value={m.id}>{m.label ?? m.id}</option>
				{/each}
			</datalist>
		</Field>
	{/if}
	{#if problem}
		<p class="text-xs text-danger sm:col-span-3" role="status">{problem}</p>
	{/if}
	{#if name}
		<input type="hidden" {name} value={value ? JSON.stringify(value) : ''} />
	{/if}
</div>
