<script lang="ts">
	import { Plus, Search } from '@lucide/svelte';
	import { STEPS } from './catalog.ts';
	import { stepIcon } from './icons.ts';
	import SidePanel from './SidePanel.svelte';

	let {
		where,
		onpick,
		oncancel,
		modules = []
	}: {
		/** Where the step goes, e.g. "Add a step after greet". */
		where: string;
		onpick: (type: string) => void;
		oncancel: () => void;
		/** Active feature modules: their steps are offered. */
		modules?: string[];
	} = $props();

	const groups = ['Actions', 'Data', 'Control flow', 'Finish'] as const;
	let query = $state('');
	let menu = $state<HTMLElement>();
	let search = $state<HTMLInputElement>();
	$effect(() => {
		search?.focus({ preventScroll: true });
	});
	let offered = $derived(STEPS.filter((s) => !s.module || modules.includes(s.module)));
	let shown = $derived.by(() => {
		const q = query.trim().toLowerCase();
		if (!q) return offered;
		return offered.filter((s) => `${s.label} ${s.description} ${s.type}`.toLowerCase().includes(q));
	});

	function items() {
		return [...(menu?.querySelectorAll<HTMLElement>('[role="menuitem"]') ?? [])];
	}
	function onkeydown(e: KeyboardEvent) {
		if (e.key === 'Escape') {
			oncancel();
			return;
		}
		if (e.key !== 'ArrowDown' && e.key !== 'ArrowUp') return;
		e.preventDefault();
		const list = items();
		const at = list.indexOf(document.activeElement as HTMLElement);
		const next = at < 0 ? 0 : (at + (e.key === 'ArrowDown' ? 1 : list.length - 1)) % list.length;
		list[next]?.focus();
	}
</script>

<SidePanel
	icon={Plus}
	kicker="Add a step"
	title={where.replace(/^Add a step /, 'Goes ')}
	onclose={oncancel}
>
	<!-- svelte-ignore a11y_no_static_element_interactions -->
	<div class="flex flex-col gap-2" {onkeydown}>
		<label
			class="flex h-9 items-center gap-2 rounded-full border border-border-strong bg-surface px-3 text-fg-subtle focus-within:border-accent"
		>
			<Search size={15} class="shrink-0" />
			<input
				bind:this={search}
				bind:value={query}
				class="min-w-0 flex-1 bg-transparent text-sm text-fg outline-none"
				placeholder="Find a step: ticket, AI, HTTP…"
				aria-label="Find a step"
				autocomplete="off"
				onkeydown={(e) => {
					if (e.key === 'Enter') items()[0]?.click();
				}}
			/>
		</label>
		<div bind:this={menu} role="menu" aria-label="Step types" tabindex="-1" class="flex flex-col">
			{#each groups as group (group)}
				{@const inGroup = shown.filter((s) => s.group === group)}
				{#if inGroup.length > 0}
					<p
						class="px-1 pt-3 pb-1 text-[11.5px] font-bold tracking-[0.08em] text-fg-subtle uppercase"
					>
						{group}
					</p>
					{#each inGroup as spec (spec.type)}
						{@const Icon = stepIcon(spec.group, spec.type)}
						<button
							type="button"
							role="menuitem"
							class="flex w-full items-start gap-2.5 rounded-control px-1.5 py-1.5 text-left hover:bg-accent-soft focus:bg-accent-soft focus:outline-none"
							onclick={() => onpick(spec.type)}
						>
							<span
								class="grid size-7 shrink-0 place-items-center rounded-control {group ===
								'Control flow'
									? 'bg-warning/15 text-warning'
									: group === 'Finish'
										? 'bg-danger/10 text-danger'
										: 'bg-accent-soft text-accent'}"
							>
								<Icon size={15} />
							</span>
							<span class="min-w-0">
								<span class="block text-[13.5px] font-semibold text-fg">{spec.label}</span>
								<span class="block text-xs leading-snug text-fg-muted">{spec.description}</span>
							</span>
						</button>
					{/each}
				{/if}
			{/each}
			{#if shown.length === 0}
				<p class="px-1 py-2 text-sm text-fg-muted">No step matches “{query}”.</p>
			{/if}
		</div>
	</div>
</SidePanel>
