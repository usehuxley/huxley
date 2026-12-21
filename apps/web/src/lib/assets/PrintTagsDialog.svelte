<script lang="ts">
	import { invalidateAll } from '$app/navigation';
	import { resolve } from '$app/paths';
	import { Printer } from '@lucide/svelte';
	import { Button, Dialog, Field, Input, Select, toast } from '@usehuxley/ui';
	import type { components } from '@usehuxley/api-client';

	type LabelFormat = components['schemas']['AssetLabelFormat'];
	type Code = components['schemas']['AssetLabelCode'];
	type Logo = components['schemas']['AssetLabelLogo'];
	type LabelField = components['schemas']['AssetLabelField'];

	type Props = {
		open?: boolean;
		/** The assets to print, one label each. */
		assetIds: string[];
		/** How many of them have no tag yet. */
		untagged: number;
		formats: LabelFormat[];
		/** Whether the user may give assets generated tags. */
		canWrite: boolean;
	};

	let { open = $bindable(false), assetIds, untagged, formats, canWrite }: Props = $props();

	/** The last choices, kept in this browser. */
	const KEY = 'hx-asset-labels';
	type Choices = { format: string; code: Code; logo: Logo; fields: LabelField[] };
	const saved = ((): Partial<Choices> => {
		try {
			return JSON.parse(localStorage.getItem(KEY) ?? '{}') as Partial<Choices>;
		} catch {
			return {};
		}
	})();

	// The starting choices (props read once, when the dialog is made).
	const firstFormat = () =>
		formats.some((f) => f.key === saved.format) ? (saved.format ?? '') : (formats[0]?.key ?? '');
	const mayGenerate = () => canWrite;
	let format = $state(firstFormat());
	let code = $state<Code>(saved.code ?? 'qr');
	let logo = $state<Logo>(saved.logo ?? 'none');
	let fields = $state<LabelField[]>(saved.fields ?? ['name', 'client']);
	let start = $state(1);
	let generate = $state(mayGenerate());
	let busy = $state(false);

	let chosen = $derived(formats.find((f) => f.key === format));
	let perPage = $derived(chosen ? chosen.columns * chosen.rows : 1);
	let isSheet = $derived(chosen?.kind === 'sheet');
	$effect(() => {
		if (start > perPage) start = perPage;
	});

	const FIELDS: { value: LabelField; label: string }[] = [
		{ value: 'name', label: 'Name' },
		{ value: 'client', label: 'Client' },
		{ value: 'serial', label: 'Serial number' }
	];
	const toggle = (field: LabelField, on: boolean) => {
		fields = FIELDS.map((f) => f.value).filter((f) => (f === field ? on : fields.includes(f)));
	};
	let options = $derived([
		...formats
			.filter((f) => f.kind === 'sheet')
			.map((f) => ({ value: f.key, label: `Sheet: ${f.name}` })),
		...formats
			.filter((f) => f.kind !== 'sheet')
			.map((f) => ({ value: f.key, label: `Label printer: ${f.name}` }))
	]);

	async function print(event: SubmitEvent) {
		event.preventDefault();
		busy = true;
		try {
			localStorage.setItem(KEY, JSON.stringify({ format, code, logo, fields }));
		} catch {
			// Storage may be off; the choices just aren't remembered.
		}
		try {
			const response = await fetch(resolve('/(app)/assets/labels'), {
				method: 'POST',
				headers: { 'content-type': 'application/json' },
				body: JSON.stringify({
					assetIds,
					format,
					code,
					logo,
					fields,
					start: isSheet ? start : 1,
					generateTags: canWrite && generate && untagged > 0
				})
			});
			if (!response.ok) {
				const problem = (await response.json().catch(() => null)) as {
					detail?: string;
					errors?: { detail?: string }[];
				} | null;
				toast.push({
					title: 'Could not make the labels.',
					description: problem?.errors?.[0]?.detail ?? problem?.detail,
					tone: 'danger'
				});
				return;
			}
			const name =
				/filename="([^"]+)"/.exec(response.headers.get('content-disposition') ?? '')?.[1] ??
				'asset-tags.pdf';
			const url = URL.createObjectURL(await response.blob());
			const link = document.createElement('a');
			link.href = url;
			link.download = name;
			document.body.append(link);
			link.click();
			link.remove();
			setTimeout(() => URL.revokeObjectURL(url), 10_000);
			open = false;
			toast.push({ title: 'Labels ready to print.', tone: 'success' });
			// Generated tags show on the page.
			if (generate && untagged > 0) await invalidateAll();
		} finally {
			busy = false;
		}
	}
</script>

<Dialog
	bind:open
	title={assetIds.length === 1 ? 'Print Tag' : `Print ${assetIds.length} Tags`}
	description="A PDF sized to the labels. Print it at actual size (100%), not fit to page."
>
	<form id="print-tags" class="flex flex-col gap-4" onsubmit={print}>
		<Field label="Labels" for="label-format">
			<Select id="label-format" name="format" bind:value={format} {options} />
		</Field>
		{#if isSheet}
			<Field
				label="Start at label"
				for="label-start"
				hint="On a part-used sheet: the first free label, counting across then down."
			>
				<Input
					id="label-start"
					name="start"
					type="number"
					min={1}
					max={perPage}
					bind:value={start}
					class="w-28"
				/>
			</Field>
		{/if}
		<div class="grid gap-4 sm:grid-cols-2">
			<Field label="Code" for="label-code">
				<Select
					id="label-code"
					name="code"
					bind:value={code}
					options={[
						{ value: 'qr', label: "QR code (the asset's page)" },
						{ value: 'code128', label: 'Barcode (Code 128 of the tag)' },
						{ value: 'none', label: 'No code' }
					]}
				/>
			</Field>
			<Field label="Logo" for="label-logo">
				<Select
					id="label-logo"
					name="logo"
					bind:value={logo}
					options={[
						{ value: 'none', label: 'No logo' },
						{ value: 'provider', label: 'Our logo' },
						{ value: 'client', label: "The client's logo" }
					]}
				/>
			</Field>
		</div>
		<fieldset class="flex flex-col gap-1.5">
			<legend class="mb-1.5 text-sm font-medium text-fg">Under the tag</legend>
			<div class="flex flex-wrap gap-4 text-sm text-fg">
				{#each FIELDS as field (field.value)}
					<label class="flex items-center gap-2">
						<input
							type="checkbox"
							checked={fields.includes(field.value)}
							onchange={(e) => toggle(field.value, e.currentTarget.checked)}
						/>
						{field.label}
					</label>
				{/each}
			</div>
		</fieldset>
		{#if untagged > 0}
			{#if canWrite}
				<label class="flex items-start gap-2 text-sm text-fg">
					<input type="checkbox" name="generate" bind:checked={generate} class="mt-1" />
					<span>
						Give {untagged === 1
							? 'the asset without a tag'
							: `the ${untagged} assets without a tag`}
						the next number
						<span class="block text-fg-muted">
							From the organization's own sequence, with the prefix set under Numbering in the
							organization's Organization settings (Settings → Organizations).
						</span>
					</span>
				</label>
			{:else}
				<p class="text-sm text-fg-muted">
					{untagged === 1 ? 'One asset has' : `${untagged} assets have`} no tag yet; its label shows the
					name and code only.
				</p>
			{/if}
		{/if}
		{#if logo !== 'none'}
			<p class="text-xs text-fg-subtle">
				Logos come from Branding settings. PNG and JPEG logos print; others are left off.
			</p>
		{/if}
	</form>
	{#snippet footer()}
		<Button variant="ghost" onclick={() => (open = false)}>Cancel</Button>
		<Button type="submit" form="print-tags" variant="primary" disabled={busy || !format}>
			<Printer size={16} />
			{busy ? 'Making the PDF…' : 'Download PDF'}
		</Button>
	{/snippet}
</Dialog>
