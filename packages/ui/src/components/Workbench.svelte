<script lang="ts" module>
	export type { Space, SpaceMenuGroup, SpaceMenuItem } from '../workbench';
</script>

<script lang="ts">
	import { tick, type Snippet } from 'svelte';
	import { ListX, Menu, Pin, Search, X } from '@lucide/svelte';
	import defaultMark from '../assets/huxley-mark.png';
	import Dialog from './Dialog.svelte';
	import { clockTone, clockUsed, tray, type TrayItem } from '../tray.svelte';
	import type { Space } from '../workbench';

	type Props = {
		/** Product or tenant name, used as the mark's label. */
		brand: string;
		/** The mark at the top of the rail; defaults to the Huxley butler. */
		mark?: string | null;
		spaces: Space[];
		/** Current pathname. */
		currentPath: string;
		/** Current query string (with `?`), to highlight menu items that filter a page. */
		currentSearch?: string;
		/** Opens the command palette. */
		onSearch?: () => void;
		/**
		 * Goes to a page (the app's client-side navigation), e.g. the next
		 * tab when the one shown is closed. Without it, the browser loads it.
		 */
		onNavigate?: (href: string) => void;
		/**
		 * Throws away the unsaved edits of tabs being closed (once the person
		 * has agreed to): their keys.
		 */
		onDiscard?: (keys: string[]) => void;
		/** Right side of the top bar. */
		topbar?: Snippet;
		/** Bottom of the rail, e.g. settings and the user. */
		railEnd?: Snippet;
		/** The page fills the space under the top bar, edge to edge (e.g. an editor). */
		flush?: boolean;
		/** The keyboard shortcuts list is open (`?`, or e.g. a menu item). */
		shortcutsOpen?: boolean;
		/**
		 * Where this browser remembers that the menu beside the rail is hidden
		 * (localStorage), e.g. one key per person.
		 */
		menuKey?: string;
		children: Snippet;
	};

	let {
		brand,
		mark = null,
		spaces,
		currentPath,
		currentSearch = '',
		onSearch,
		onNavigate = (href: string) => window.location.assign(href),
		onDiscard,
		topbar,
		railEnd,
		flush = false,
		shortcutsOpen = $bindable(false),
		menuKey = 'hx-menu-hidden',
		children
	}: Props = $props();

	let menuOpen = $state(false);

	// Wide screens dock the space's menu beside the rail; the three-line button
	// hides or shows it (remembered). Narrower ones open it as a sheet.
	const WIDE = '(min-width: 80rem)';
	let wide = $state(true);
	let menuHidden = $state(false);
	$effect(() => {
		const query = window.matchMedia(WIDE);
		wide = query.matches;
		const changed = (e: MediaQueryListEvent) => (wide = e.matches);
		query.addEventListener('change', changed);
		return () => query.removeEventListener('change', changed);
	});
	$effect(() => {
		try {
			menuHidden = localStorage.getItem(menuKey) === '1';
		} catch {
			menuHidden = false;
		}
	});
	function toggleMenu() {
		if (!window.matchMedia(WIDE).matches) {
			menuOpen = true;
			return;
		}
		menuHidden = !menuHidden;
		try {
			if (menuHidden) localStorage.setItem(menuKey, '1');
			else localStorage.removeItem(menuKey);
		} catch {
			// Not remembered, e.g. storage is blocked: it still toggles.
		}
	}
	let now = $state(Date.now());

	$effect(() => {
		tray.restore();
		const timer = setInterval(() => (now = Date.now()), 30_000);
		return () => clearInterval(timer);
	});

	function within(path: string, prefix: string) {
		if (prefix === '/') return path === '/';
		return path === prefix || path.startsWith(prefix + '/');
	}

	let activeSpace = $derived.by(() => {
		let best: Space | undefined;
		let bestLen = -1;
		for (const s of spaces) {
			for (const p of s.paths) {
				if (within(currentPath, p) && p.length > bestLen) {
					best = s;
					bestLen = p.length;
				}
			}
		}
		return best;
	});

	let activeItem = $derived.by(() => {
		const items = (activeSpace?.menu ?? []).flatMap((g) => g.items);
		const exact = items.find((i) => i.href === currentPath + currentSearch);
		if (exact) return exact.href;
		let best: string | undefined;
		let bestLen = -1;
		for (const i of items) {
			if (i.href.includes('?')) continue;
			for (const p of [i.href, ...(i.paths ?? [])]) {
				if (within(currentPath, p) && p.length > bestLen) {
					best = i.href;
					bestLen = p.length;
				}
			}
		}
		return best;
	});

	let hasMenu = $derived((activeSpace?.menu ?? []).some((g) => g.items.length > 0));

	function trayActive(item: TrayItem) {
		return item.href.split('?')[0] === currentPath;
	}

	function ringStyle(item: TrayItem) {
		if (!item.clock) return '';
		const used = Math.min(1, clockUsed(item.clock, now));
		const tone = clockTone(clockUsed(item.clock, now));
		const color = item.clock.paused
			? 'var(--hx-fg-subtle)'
			: tone === 'danger'
				? 'var(--hx-danger)'
				: tone === 'warn'
					? 'var(--hx-warning)'
					: 'var(--hx-success)';
		return `--used:${used};--ring:${color}`;
	}

	function clockText(item: TrayItem) {
		if (!item.clock) return '';
		if (item.clock.paused) return 'SLA paused';
		const left = new Date(item.clock.due).getTime() - now;
		const mins = Math.round(Math.abs(left) / 60_000);
		const text =
			mins >= 1440
				? `${Math.round(mins / 1440)}d`
				: `${Math.floor(mins / 60)}:${String(mins % 60).padStart(2, '0')}`;
		return left < 0 ? `SLA breached ${text} ago` : `SLA ${text} left`;
	}

	/**
	 * Closing the tab that's shown leaves its page, like a browser: for the
	 * tab beside it (the next, else the one before), or with none left, the
	 * section's list (e.g. Workflows) or home.
	 */
	/** Whether closing these tabs may go ahead: asks when any has unsaved edits. */
	function mayClose(items: TrayItem[]): boolean {
		const unsaved = items.filter((i) => i.unsaved);
		if (!unsaved.length) return true;
		const what =
			unsaved.length === 1
				? `${unsaved[0].title} has changes that aren't saved.`
				: `${unsaved.length} tabs have changes that aren't saved.`;
		if (!confirm(`${what} Close and throw them away?`)) return false;
		onDiscard?.(unsaved.map((i) => i.key));
		return true;
	}

	function close(event: MouseEvent, key: string) {
		event.preventDefault();
		event.stopPropagation();
		const at = tray.items.findIndex((i) => i.key === key);
		if (at >= 0 && !mayClose([tray.items[at]])) return;
		const shown = at >= 0 && trayActive(tray.items[at]);
		tray.close(key);
		if (shown) onNavigate((tray.items[at] ?? tray.items[at - 1])?.href ?? activeItem ?? '/');
	}

	function closeAll() {
		if (!mayClose(tray.items.filter((i) => !i.pinned))) return;
		const shown = tray.items.some((i) => !i.pinned && trayActive(i));
		tray.closeAll();
		if (shown) onNavigate(activeItem ?? '/');
	}

	function togglePin(event: MouseEvent, item: TrayItem) {
		event.preventDefault();
		event.stopPropagation();
		tray.pin(item.key, !item.pinned);
	}

	let unpinned = $derived(tray.items.filter((i) => !i.pinned).length);

	// Reordering by dragging: where the dragged tab would go (an index to
	// insert before, in the list as it is).
	let dragging: string | null = $state(null);
	let dropAt: number | null = $state(null);

	function dragStart(event: DragEvent, key: string) {
		dragging = key;
		if (event.dataTransfer) {
			event.dataTransfer.effectAllowed = 'move';
			event.dataTransfer.setData('text/plain', key);
		}
	}

	function dragOver(event: DragEvent, index: number) {
		if (!dragging) return;
		event.preventDefault();
		if (event.dataTransfer) event.dataTransfer.dropEffect = 'move';
		const box = (event.currentTarget as HTMLElement).getBoundingClientRect();
		dropAt = event.clientX < box.left + box.width / 2 ? index : index + 1;
	}

	function drop(event: DragEvent) {
		event.preventDefault();
		if (dragging && dropAt !== null) tray.move(dragging, dropAt);
		dragEnd();
	}

	function dragEnd() {
		dragging = null;
		dropAt = null;
	}

	// ---------- the tab bar scrolls with the wheel ----------
	let trayEl = $state<HTMLElement>();
	$effect(() => {
		const el = trayEl;
		if (!el) return;
		// Not passive: a vertical wheel turns into scrolling sideways.
		const wheel = (event: WheelEvent) => {
			if (el.scrollWidth <= el.clientWidth) return;
			const delta = Math.abs(event.deltaX) > Math.abs(event.deltaY) ? 0 : event.deltaY;
			if (!delta) return;
			event.preventDefault();
			el.scrollLeft += delta;
		};
		el.addEventListener('wheel', wheel, { passive: false });
		return () => el.removeEventListener('wheel', wheel);
	});
	// The shown tab stays in view.
	$effect(() => {
		void currentPath;
		void tray.items.length;
		tick().then(() =>
			trayEl
				?.querySelector<HTMLElement>('[aria-selected="true"]')
				?.scrollIntoView({ block: 'nearest', inline: 'nearest' })
		);
	});

	// ---------- keyboard shortcuts ----------
	let railSpaces = $derived(spaces.filter((s) => s.railButton !== false));
	let menuItems = $derived((activeSpace?.menu ?? []).flatMap((g) => g.items));

	/** Where typing goes, so shortcuts leave it alone. */
	function typing(target: EventTarget | null): boolean {
		const el = target as HTMLElement | null;
		return (
			!!el &&
			(el.isContentEditable ||
				el.tagName === 'INPUT' ||
				el.tagName === 'TEXTAREA' ||
				el.tagName === 'SELECT')
		);
	}

	function openTab(index: number) {
		const item = tray.items[index];
		if (item) onNavigate(item.href);
	}

	function onKey(event: KeyboardEvent) {
		if (event.defaultPrevented || event.ctrlKey || event.metaKey || typing(event.target)) return;
		if (!event.altKey) {
			if (event.key === '?') {
				event.preventDefault();
				shortcutsOpen = true;
			}
			return;
		}
		// Digits by position (event.code): Alt+digit types symbols on macOS.
		const digit = /^Digit([1-9])$/.exec(event.code)?.[1];
		const current = tray.items.findIndex(trayActive);
		if (digit && event.shiftKey) {
			// Alt+Shift+1…: the spaces in the rail.
			const space = railSpaces[Number(digit) - 1];
			if (!space) return;
			event.preventDefault();
			onNavigate(space.href);
		} else if (digit) {
			// Alt+1…8: that tab; Alt+9: the last, as browsers do.
			event.preventDefault();
			openTab(digit === '9' ? tray.items.length - 1 : Number(digit) - 1);
		} else if (event.code === 'BracketLeft' || event.code === 'BracketRight') {
			// Alt+[ and Alt+]: the tab before or after the one shown.
			if (!tray.items.length) return;
			event.preventDefault();
			const step = event.code === 'BracketLeft' ? -1 : 1;
			const from = current < 0 ? (step > 0 ? -1 : 0) : current;
			openTab((from + step + tray.items.length) % tray.items.length);
		} else if (!event.shiftKey && (event.key === 'ArrowUp' || event.key === 'ArrowDown')) {
			// Alt+↑ and Alt+↓: the space's menu, item by item.
			if (!menuItems.length) return;
			event.preventDefault();
			const at = menuItems.findIndex((i) => i.href === activeItem);
			const step = event.key === 'ArrowUp' ? -1 : 1;
			const next = at < 0 ? 0 : (at + step + menuItems.length) % menuItems.length;
			onNavigate(menuItems[next].href);
		}
	}

	/** What each shortcut does, for the list `?` opens. */
	let shortcuts = $derived([
		{ keys: ['Alt', '1…8'], does: 'Open that tab' },
		{ keys: ['Alt', '9'], does: 'Open the last tab' },
		{ keys: ['Alt', '['], does: 'Previous tab' },
		{ keys: ['Alt', ']'], does: 'Next tab' },
		{ keys: ['Alt', 'Shift', '←/→'], does: 'Move the focused tab' },
		...railSpaces
			.slice(0, 9)
			.map((s, i) => ({ keys: ['Alt', 'Shift', String(i + 1)], does: `Go to ${s.label}` })),
		{ keys: ['Alt', '↑/↓'], does: 'Previous or next item in the menu' },
		...(onSearch ? [{ keys: ['Ctrl/⌘', 'K'], does: 'Search or jump' }] : []),
		{ keys: ['Ctrl/⌘', 'S'], does: 'Save the draft, in an editor' },
		{ keys: ['?'], does: 'Show these shortcuts' }
	]);

	/** Alt+Shift+←/→ moves the focused tab, for keyboards. */
	async function moveByKey(event: KeyboardEvent, key: string, index: number) {
		if (!event.altKey || !event.shiftKey) return;
		if (event.key !== 'ArrowLeft' && event.key !== 'ArrowRight') return;
		event.preventDefault();
		tray.move(key, event.key === 'ArrowLeft' ? index - 1 : index + 2);
		await tick();
		document.querySelector<HTMLElement>(`[data-tray-key="${CSS.escape(key)}"]`)?.focus();
	}
</script>

{#snippet spaceMenu()}
	<h2 class="px-2.5 pt-0.5 pb-3 text-lg font-extrabold tracking-tight text-fg">
		{activeSpace?.label}
	</h2>
	{#each activeSpace?.menu ?? [] as group, gi (gi)}
		{#if group.items.length > 0}
			{#if group.label}
				<p
					class="px-2.5 pt-4 pb-1.5 text-[11.5px] font-bold tracking-[0.08em] text-fg-subtle uppercase"
				>
					{group.label}
				</p>
			{/if}
			<ul class="flex flex-col gap-0.5">
				{#each group.items as item (item.href)}
					{@const on = item.href === activeItem}
					<li>
						<a
							href={item.href}
							aria-current={on ? 'page' : undefined}
							onclick={() => (menuOpen = false)}
							class="flex items-center gap-2 rounded-control px-2.5 py-1.5 text-sm {on
								? 'bg-accent-soft font-semibold text-fg'
								: 'font-medium text-fg-muted hover:bg-surface-sunken hover:text-fg'}"
						>
							<span class="min-w-0 flex-1 truncate">{item.label}</span>
							{#if item.count != null}
								<span
									class="font-mono text-xs tabular-nums {item.hot && item.count > 0
										? 'font-semibold text-danger'
										: 'text-fg-subtle'}"
								>
									{item.count}
								</span>
							{/if}
						</a>
					</li>
				{/each}
			</ul>
		{/if}
	{/each}
{/snippet}

<div class="workbench flex min-h-dvh bg-bg text-fg">
	<!-- Rail: the five spaces. A bottom bar on phones. -->
	<nav
		class="fixed inset-x-0 bottom-0 z-30 flex items-center justify-around bg-rail px-2 pt-1.5 pb-[calc(0.375rem+env(safe-area-inset-bottom,0px))] md:sticky md:top-0 md:h-dvh md:w-[76px] md:flex-none md:flex-col md:justify-start md:gap-1 md:py-3"
		aria-label="Spaces"
	>
		<a
			href="/"
			class="mb-3 hidden size-11 place-items-center overflow-hidden rounded-full bg-[#e7ebef] md:grid"
			aria-label="{brand} home"
		>
			<img src={mark ?? defaultMark} alt="" class="size-10 object-contain" />
		</a>
		{#each railSpaces as space, si (space.id)}
			{@const on = space.id === activeSpace?.id}
			<a
				href={space.href}
				aria-current={on ? 'page' : undefined}
				aria-keyshortcuts={si < 9 ? `Alt+Shift+${si + 1}` : undefined}
				title={si < 9 ? `${space.label} (Alt+Shift+${si + 1})` : space.label}
				class="relative flex flex-1 flex-col items-center gap-1 rounded-lg px-1 pt-2 pb-1.5 text-[11.5px] font-semibold md:w-[62px] md:flex-none {on
					? 'bg-rail-raised text-rail-fg-active'
					: 'text-rail-fg hover:bg-rail-raised hover:text-rail-fg-active'}"
			>
				<space.icon size={19} class={on ? 'text-eye' : ''} />
				<span>{space.label}</span>
				{#if space.badge}
					<span
						class="absolute top-1 right-2 grid h-[17px] min-w-[17px] place-items-center rounded-full bg-danger px-1 text-[10.5px] font-bold text-danger-fg"
						aria-label="{space.badge} need attention"
					>
						{space.badge > 99 ? '99+' : space.badge}
					</span>
				{/if}
			</a>
		{/each}
		<div class="hidden flex-1 md:block"></div>
		{#if railEnd}
			<div class="hidden flex-col items-center gap-2 md:flex">{@render railEnd()}</div>
		{/if}
	</nav>

	<!-- The open space's menu: a column on wide screens, a sheet below that. -->
	{#if hasMenu}
		<aside
			class="sticky top-0 hidden h-dvh w-56 flex-none overflow-y-auto border-r border-border bg-surface px-2.5 py-4 {menuHidden
				? ''
				: 'xl:block'}"
			id="space-menu"
			aria-label="{activeSpace?.label} menu"
		>
			{@render spaceMenu()}
		</aside>
	{/if}

	<div class="flex min-w-0 flex-1 flex-col pb-[calc(4rem+env(safe-area-inset-bottom,0px))] md:pb-0">
		<header
			class="sticky top-0 z-20 flex min-h-14 items-stretch gap-3 border-b border-border bg-surface px-3 md:px-4"
		>
			{#if hasMenu}
				<button
					type="button"
					class="grid size-9 flex-none place-items-center self-center rounded-control text-fg-muted hover:bg-surface-sunken hover:text-fg"
					aria-label={wide
						? `${menuHidden ? 'Show' : 'Hide'} ${activeSpace?.label} menu`
						: `Open ${activeSpace?.label} menu`}
					aria-controls={wide ? 'space-menu' : undefined}
					aria-expanded={wide ? !menuHidden : menuOpen}
					onclick={toggleMenu}
				>
					<Menu size={19} />
				</button>
			{/if}
			{#if onSearch}
				<button
					type="button"
					onclick={onSearch}
					aria-label="Search or jump to…"
					class="flex h-9 w-9 flex-none items-center justify-center gap-2 self-center rounded-control border border-border bg-bg text-sm text-fg-subtle hover:border-border-strong sm:w-56 sm:justify-start sm:px-2.5"
				>
					<Search size={16} class="shrink-0" />
					<span class="hidden flex-1 text-left sm:inline">Search or jump…</span>
					<kbd
						class="hidden rounded border border-border bg-surface px-1.5 font-mono text-[11px] sm:inline"
					>
						⌘K
					</kbd>
				</button>
			{/if}

			<!-- The work tray: everything open, as tabs. -->
			<div
				bind:this={trayEl}
				class="tray flex min-w-0 flex-1 items-end gap-1 overflow-x-auto [scrollbar-width:none]"
				role="tablist"
				aria-label="Open work"
				tabindex="-1"
				ondragover={(e) => dragging && e.preventDefault()}
				ondrop={drop}
			>
				{#each tray.items as item, i (item.key)}
					{@const on = trayActive(item)}
					<!-- Tabs, not links: each is an open document, like a browser tab. -->
					<div
						role="presentation"
						class="tray-tab group relative flex h-[46px] max-w-60 flex-none items-center gap-2 rounded-t-lg border border-b-0 pr-1 pl-2.5 {on
							? 'border-border-strong bg-bg text-fg'
							: 'border-border bg-bg text-fg-muted hover:text-fg'} {dragging === item.key
							? 'opacity-50'
							: ''}"
						data-on={on || undefined}
						data-pinned={item.pinned || undefined}
						data-drop={dragging && dragging !== item.key
							? dropAt === i
								? 'before'
								: dropAt === i + 1
									? 'after'
									: undefined
							: undefined}
						draggable="true"
						ondragstart={(e) => dragStart(e, item.key)}
						ondragover={(e) => dragOver(e, i)}
						ondrop={drop}
						ondragend={dragEnd}
					>
						<a
							href={item.href}
							class="flex min-w-0 items-center gap-2 after:absolute after:inset-0"
							role="tab"
							id="tray-tab-{i}"
							data-tray-key={item.key}
							aria-selected={on}
							draggable="false"
							aria-keyshortcuts="Alt+Shift+ArrowLeft Alt+Shift+ArrowRight{i < 8
								? ` Alt+${i + 1}`
								: ''}"
							title={item.clock ? `${item.title} · ${clockText(item)}` : item.title}
							onkeydown={(e) => moveByKey(e, item.key, i)}
						>
							{#if item.clock}
								<span class="ring" style={ringStyle(item)} aria-hidden="true"></span>
							{:else if item.kind === 'run'}
								<span
									class="grid size-[22px] flex-none place-items-center rounded-full bg-accent-soft text-accent {item.state ===
									'running'
										? 'animate-pulse'
										: ''}"
									aria-hidden="true"
								>
									<span class="size-2 rounded-full bg-current"></span>
								</span>
							{:else}
								<span
									class="grid size-[22px] flex-none place-items-center rounded-full bg-surface-sunken text-[11px] font-extrabold text-fg-muted"
									style={item.color ? `background:${item.color};color:#fff` : ''}
									aria-hidden="true"
								>
									{item.title.trim().charAt(0).toUpperCase()}
								</span>
							{/if}
							<span class="flex min-w-0 flex-col leading-tight">
								<span class="flex items-center gap-1.5">
									<span class="truncate text-[13px] font-semibold">{item.title}</span>
									{#if item.unsaved}
										<span
											class="size-1.5 flex-none rounded-full bg-warning"
											title="Unsaved changes"
											role="img"
											aria-label="Unsaved changes"
										></span>
									{/if}
								</span>
								<span class="truncate text-[11.5px] text-fg-subtle">
									{item.clock ? clockText(item) : (item.subtitle ?? '')}
								</span>
							</span>
						</a>
						<button
							type="button"
							class="relative z-10 grid size-[22px] flex-none place-items-center rounded hover:bg-surface-sunken focus-visible:opacity-100 {item.pinned
								? 'text-accent'
								: 'text-fg-subtle opacity-0 group-hover:opacity-100 hover:text-fg [@media(hover:none)]:opacity-100'}"
							aria-label={item.pinned ? 'Unpin tab' : 'Pin tab'}
							aria-pressed={!!item.pinned}
							aria-describedby="tray-tab-{i}"
							title={item.pinned
								? 'Unpin: close all closes it too'
								: 'Pin: close all keeps it open'}
							onclick={(e) => togglePin(e, item)}
						>
							<Pin size={13} class={item.pinned ? 'fill-current' : ''} />
						</button>
						<button
							type="button"
							class="relative z-10 grid size-[22px] flex-none place-items-center rounded text-fg-subtle hover:bg-surface-sunken hover:text-fg"
							aria-label="Close tab"
							aria-describedby="tray-tab-{i}"
							onclick={(e) => close(e, item.key)}
						>
							<X size={14} />
						</button>
					</div>
				{/each}
			</div>
			{#if unpinned > 0}
				<button
					type="button"
					class="grid size-8 flex-none place-items-center self-center rounded-control text-fg-subtle hover:bg-surface-sunken hover:text-fg"
					aria-label="Close all tabs"
					title={tray.items.length > unpinned
						? 'Close all tabs (pinned tabs stay open)'
						: 'Close all tabs'}
					onclick={closeAll}
				>
					<ListX size={17} />
				</button>
			{/if}

			<div class="flex flex-none items-center gap-1">
				{#if topbar}{@render topbar()}{/if}
			</div>
		</header>
		<main class={flush ? 'flex min-w-0 flex-1 flex-col' : 'flex-1 px-4 py-6 md:px-8'}>
			{@render children()}
		</main>
	</div>
</div>

{#if menuOpen && hasMenu}
	<button
		type="button"
		class="fixed inset-0 z-40 bg-overlay xl:hidden"
		aria-label="Close menu"
		onclick={() => (menuOpen = false)}
	></button>
	<aside
		class="fixed inset-y-0 left-0 z-50 w-72 overflow-y-auto bg-surface px-2.5 py-4 shadow-overlay xl:hidden"
		aria-label="{activeSpace?.label} menu"
	>
		<button
			type="button"
			class="absolute top-3 right-3 grid size-8 place-items-center rounded-control text-fg-muted hover:bg-surface-sunken"
			aria-label="Close menu"
			onclick={() => (menuOpen = false)}
		>
			<X size={18} />
		</button>
		{@render spaceMenu()}
	</aside>
{/if}

<svelte:window onkeydown={onKey} />

<Dialog bind:open={shortcutsOpen} title="Keyboard shortcuts">
	<dl class="grid grid-cols-[auto_minmax(0,1fr)] items-center gap-x-5 gap-y-2 text-sm">
		{#each shortcuts as s (s.does)}
			<dt class="flex gap-1">
				{#each s.keys as k (k)}
					<kbd
						class="rounded border border-border-strong bg-surface-sunken px-1.5 py-0.5 font-mono text-xs text-fg"
					>
						{k}
					</kbd>
				{/each}
			</dt>
			<dd class="text-fg-muted">{s.does}</dd>
		{/each}
	</dl>
	<p class="mt-4 text-xs text-fg-subtle">They don't apply while you're typing in a field.</p>
</Dialog>

<style>
	.ring {
		width: 22px;
		height: 22px;
		flex: none;
		border-radius: 9999px;
		display: grid;
		place-items: center;
		background: conic-gradient(var(--ring) calc(var(--used) * 360deg), var(--hx-surface-sunken) 0);
	}
	.ring::after {
		content: '';
		width: 14px;
		height: 14px;
		border-radius: 9999px;
		background: var(--hx-bg);
	}
	/* Fade the last tab out when more are scrolled off to the right. */
	.tray {
		mask-image: linear-gradient(to right, #000 calc(100% - 24px), transparent);
	}
	/* Where a dragged tab would land. */
	.tray-tab[data-drop]::before {
		content: '';
		position: absolute;
		top: 4px;
		bottom: 0;
		width: 2px;
		border-radius: 1px;
		background: var(--hx-accent);
	}
	.tray-tab[data-drop='before']::before {
		left: -4px;
	}
	.tray-tab[data-drop='after']::before {
		right: -4px;
	}
	.tray-tab[data-on]::after {
		content: '';
		position: absolute;
		left: 0;
		right: 0;
		bottom: -1px;
		height: 2px;
		background: var(--hx-bg);
	}
</style>
