<script lang="ts">
	import PageTitle from '#lib/PageTitle.svelte';
	import { enhance, type SubmitFunction } from '$app/forms';
	import { resolve } from '$app/paths';
	import {
		AlarmClock,
		ArrowDownNarrowWide,
		ArrowRightLeft,
		ArrowUpNarrowWide,
		CalendarPlus,
		ChevronDown,
		ChevronsUp,
		CircleCheck,
		CirclePlus,
		Headset,
		KeyRound,
		LockKeyhole,
		Pencil,
		UserRound,
		Zap,
		Clock,
		Download,
		LayoutPanelLeft,
		Link2,
		Lock,
		Mail,
		Merge,
		MessageSquare,
		PanelRightClose,
		PanelRightOpen,
		Play,
		Sparkles,
		Square,
		X
	} from '@lucide/svelte';
	import {
		Badge,
		Button,
		Card,
		Dialog,
		Field,
		HuxleyMark,
		Input,
		Select,
		clockTone,
		clockUsed,
		toast,
		tray
	} from '@usehuxley/ui';
	import { describe } from '#lib/tickets/activity.ts';
	import {
		CONVERSATION_KEY,
		ORDERS,
		SHOWS,
		arrange,
		normalizePrefs,
		voiceOf,
		type Order,
		type Show,
		type Voice
	} from '#lib/tickets/conversation.ts';
	import { clockLines } from '#lib/tickets/sla.ts';
	import {
		LEVELS,
		NOTE_KINDS,
		PRIORITIES,
		SOURCES,
		ago,
		categoryTone,
		priorityOf
	} from '#lib/tickets/labels.ts';
	import { formatDuration, parseDuration } from '#lib/tickets/duration.ts';
	import { localInstant, plusMinutes, span } from '#lib/tickets/appointments.ts';
	import { clock, timers } from '#lib/time/timer.svelte.ts';
	import { describePresence, type Viewer } from '#lib/tickets/presence.ts';
	import ActionsCard from '#lib/forms/ActionsCard.svelte';
	import KnowledgeCard from '#lib/kb/KnowledgeCard.svelte';
	import TicketAssetsCard from '#lib/assets/TicketAssetsCard.svelte';
	import ExpensesCard from '#lib/expenses/ExpensesCard.svelte';
	import PartsCard from '#lib/inventory/PartsCard.svelte';
	import RequirementsDialog from '#lib/workforce/RequirementsDialog.svelte';
	import CsatCard from '#lib/tickets/CsatCard.svelte';
	import SentimentCard from '#lib/tickets/SentimentCard.svelte';
	import InsightCard from '#lib/tickets/InsightCard.svelte';
	import ChangeCard from '#lib/tickets/ChangeCard.svelte';
	import ProblemCard from '#lib/tickets/ProblemCard.svelte';
	import SearchField from '#lib/search/SearchField.svelte';
	import { STATUSES as PROJECT_STATUSES, label as labelOf } from '#lib/projects/labels.ts';
	import EscalateDialog from '#lib/tickets/EscalateDialog.svelte';
	import SecretLinkDialog from '#lib/secret-links/SecretLinkDialog.svelte';
	import SecretRequestDialog from '#lib/secret-links/SecretRequestDialog.svelte';
	import { escalationMode } from '#lib/tickets/escalation.ts';
	import { menuItem } from '#lib/lists/menu.ts';
	import { DropdownMenu } from 'bits-ui';
	import EscalationBanner from '#lib/tickets/EscalationBanner.svelte';
	import EditorHeader from '#lib/library/EditorHeader.svelte';
	import SectionOrder from '#lib/layout/SectionOrder.svelte';
	import {
		CENTER_SECTIONS,
		LAYOUT_KEY,
		SIDEBAR_SECTIONS,
		defaultLayout,
		normalize,
		toggled,
		type TicketLayout
	} from '#lib/tickets/layout.ts';
	import { OUTCOME } from '#lib/agreements/coverage.ts';
	import { onMount, tick, untrack } from 'svelte';
	import type { PageProps } from './$types';

	let { data, form }: PageProps = $props();
	let coverageOf = $derived(new Map((data.coverage ?? []).map((c) => [c.timeEntryId, c])));

	let ticket = $derived(data.ticket);
	let canWrite = $derived(data.user.grantedPermissions.includes('ticket:write'));
	let priority = $derived(priorityOf(ticket.priority));
	let clocks = $derived(clockLines(ticket));

	// Keep the ticket in the work tray, with its resolution clock as a ring.
	$effect(() => {
		const t = ticket;
		tray.open({
			key: `ticket:${t.id}`,
			kind: 'ticket',
			href: `/tickets/${t.id}`,
			title: `${t.reference} ${t.title}`,
			subtitle: t.orgName ?? undefined,
			clock:
				t.resolutionDueAt && t.resolutionMet == null
					? { from: t.createdAt, due: t.resolutionDueAt, paused: t.slaPaused }
					: null
		});
	});
	let statuses = $derived(data.type?.statuses ?? []);
	let statusName = (key: string) => statuses.find((s) => s.key === key)?.name ?? key;
	let hasResolution = $derived(data.notes.some((n) => n.kind === 'resolution'));

	// Statuses this one may move to (all, when the type doesn't limit them).
	let nextStatuses = $derived.by(() => {
		const allowed = data.type?.transitions[ticket.statusKey];
		const limited = data.type && Object.keys(data.type.transitions).length > 0;
		return statuses.filter(
			(s) => s.key === ticket.statusKey || !limited || (allowed ?? []).includes(s.key)
		);
	});

	let status = $state('');
	let assignee = $state('');
	let noteKind = $state('public');
	let noteBox: HTMLTextAreaElement | undefined = $state();

	/** Puts a canned response in the note (after what's written) and its kind. */
	function insert(id: string) {
		const response = data.responses.find((r) => r.id === id);
		if (!response || !noteBox) return;
		const written = noteBox.value.trimEnd();
		noteBox.value = written ? `${written}\n\n${response.body}` : response.body;
		noteKind = response.kind;
		noteBox.focus();
	}
	let secretOpen = $state(false);
	let requestOpen = $state(false);
	/** Puts a secret link in the reply, where the cursor is. */
	function insertLink(url: string) {
		if (!noteBox) return;
		const at = noteBox.selectionStart ?? noteBox.value.length;
		const before = noteBox.value.slice(0, at);
		const after = noteBox.value.slice(noteBox.selectionEnd ?? at);
		const pad = before && !/\s$/.test(before) ? ' ' : '';
		noteBox.value = `${before}${pad}${url}${after && !/^\s/.test(after) ? ' ' : ''}${after}`;
		if (noteKind === 'internal') noteKind = 'public';
		noteBox.focus();
	}
	let editing = $state(false);
	let merging = $state(false);
	let canMerge = $derived(canWrite && !ticket.mergedIntoId && ticket.statusCategory !== 'closed');
	let escalating = $derived(escalationMode(data.escalation));
	let escalateOpen = $state(false);
	const today = new Date().toLocaleDateString('en-CA');
	let workTypeId = $state('');
	let timeSpent = $state('');
	let bookWho = $state('');
	$effect(() => {
		if (!bookWho) bookWho = data.user.id;
	});
	let bookDay = $state(today);
	let bookTime = $state('09:00');
	let bookLength = $state('1h');
	let bookStarts = $derived(bookDay && bookTime ? localInstant(bookDay, bookTime) : '');
	let bookEnds = $derived.by(() => {
		const minutes = parseDuration(bookLength);
		return bookStarts && minutes && !Number.isNaN(minutes) ? plusMinutes(bookStarts, minutes) : '';
	});
	onMount(() => timers.init());

	// Who else is on this ticket: check in now, every 15 seconds, and when
	// typing starts or stops; say goodbye when the page goes.
	let viewers: Viewer[] = $state([]);
	let typing = $state(false);
	let typingTimer: ReturnType<typeof setTimeout> | undefined;
	const presenceUrl = $derived(`/tickets/${ticket.id}/presence`);
	async function checkIn(body: { typing?: boolean } = {}) {
		try {
			const res = await fetch(presenceUrl, {
				method: 'POST',
				headers: { 'content-type': 'application/json' },
				body: JSON.stringify(body)
			});
			if (res.ok) viewers = (await res.json()) as Viewer[];
		} catch {
			// Offline for a moment: the next check-in catches up.
		}
	}
	function noteTyped() {
		if (!typing) {
			typing = true;
			void checkIn({ typing: true });
		}
		clearTimeout(typingTimer);
		typingTimer = setTimeout(() => {
			typing = false;
			void checkIn({ typing: false });
		}, 6000);
	}
	$effect(() => {
		const url = presenceUrl;
		// Only the ticket restarts this: typing mustn't (the cleanup says
		// goodbye, which would race the next check-in).
		void checkIn({ typing: untrack(() => typing) });
		const beat = setInterval(() => void checkIn({ typing }), 15_000);
		const leave = () =>
			navigator.sendBeacon(
				url,
				new Blob([JSON.stringify({ leaving: true })], { type: 'application/json' })
			);
		window.addEventListener('pagehide', leave);
		return () => {
			clearInterval(beat);
			window.removeEventListener('pagehide', leave);
			leave();
		};
	});
	let billable = $state(true);
	// The first work type to start with; billable follows the type chosen.
	$effect(() => {
		if (!data.workTypes.some((w) => w.id === workTypeId)) workTypeId = data.workTypes[0]?.id ?? '';
	});
	$effect(() => {
		const kind = data.workTypes.find((w) => w.id === workTypeId);
		if (kind) billable = kind.billable;
	});
	const LINK_KINDS = [
		{ value: 'related', label: 'Related' },
		{ value: 'parent', label: 'Parent' },
		{ value: 'child', label: 'Child' },
		{ value: 'problem', label: 'Problem (its cause)' },
		{ value: 'incident', label: 'Incident (caused by this)' }
	] as const;
	$effect(() => {
		status = data.ticket.statusKey;
		assignee = data.ticket.assigneeUserId
			? `user:${data.ticket.assigneeUserId}`
			: data.ticket.assigneeTeamId
				? `team:${data.ticket.assigneeTeamId}`
				: '';
	});
	let target = $derived(statuses.find((s) => s.key === status));
	let needsResolution = $derived(
		status !== ticket.statusKey && !hasResolution && !!target?.requires.includes('resolution')
	);

	let assigneeOptions = $derived([
		{ value: '', label: 'Unassigned' },
		...data.people.map((p) => ({ value: `user:${p.value}`, label: p.label })),
		...data.teams.map((t) => ({ value: `team:${t.value}`, label: `Team: ${t.label}` }))
	]);

	// Notes and changes (sc-265, sc-266): messages (client replies,
	// technician replies, internal notes, resolutions) and what was done to
	// the ticket, in your order. Note entries in the activity are the notes
	// themselves, so they're shown once, as messages.
	type Note = (typeof data.notes)[number];
	type Change = (typeof data.activity)[number];
	type Entry =
		{ at: string; message: true; note: Note } | { at: string; message: false; change: Change };
	let entries: Entry[] = $derived([
		...data.notes.map((note) => ({ at: note.createdAt, message: true as const, note })),
		...data.activity
			.filter((a) => a.kind !== 'note')
			.map((change) => ({ at: change.at, message: false as const, change }))
	]);
	// Your order is kept for every ticket (read once, as navigating between
	// tickets keeps this page); what's shown is for this visit.
	let order: Order = $state(normalizePrefs(untrack(() => data.conversation)).order);
	let show: Show = $state('all');
	let shown = $derived(arrange(entries, order, show));
	let savingOrder: Promise<void> = Promise.resolve();
	function setOrder(next: Order) {
		if (next === order) return;
		// The reply box moves (re-made): what's written in it goes along.
		const draft = noteBox?.value ?? '';
		order = next;
		if (draft) {
			void tick().then(() => {
				if (noteBox) noteBox.value = draft;
			});
		}
		savingOrder = savingOrder.then(async () => {
			try {
				const res = await fetch(`/profile/ui-preferences/${CONVERSATION_KEY}`, {
					method: 'PUT',
					headers: { 'content-type': 'application/json' },
					body: JSON.stringify({ value: { order: next } })
				});
				if (!res.ok) throw new Error(String(res.status));
			} catch {
				toast.push({ title: 'Couldn’t save your order.', tone: 'danger' });
			}
		});
	}
	// Who a message is from, by colour, icon and label (never colour alone).
	const VOICES: Record<Voice, { label: string; icon: typeof Lock; card: string; badge: string }> = {
		client: {
			label: 'Client',
			icon: UserRound,
			card: 'border-l-cat-teal bg-surface',
			badge: 'bg-surface-sunken text-cat-teal'
		},
		technician: {
			label: 'Technician',
			icon: Headset,
			card: 'border-l-accent bg-surface',
			badge: 'bg-accent-soft text-accent'
		},
		internal: {
			label: 'Internal Note',
			icon: Lock,
			card: 'border-l-warning bg-warning-soft',
			badge: 'bg-surface text-warning'
		},
		resolution: {
			label: 'Resolution',
			icon: CircleCheck,
			card: 'border-l-success bg-success-soft',
			badge: 'bg-surface text-success'
		}
	};
	/** An activity entry's icon. */
	function changeIcon(change: Change): typeof Lock {
		const details = change.details as Record<string, unknown>;
		switch (change.kind) {
			case 'created':
				return CirclePlus;
			case 'status':
				return details.mergedInto ? Merge : ArrowRightLeft;
			case 'sla':
				return AlarmClock;
			case 'link':
				return Link2;
			case 'action':
				return Zap;
			case 'merge':
				return Merge;
			case 'escalated':
			case 'escalation_requested':
			case 'escalation_declined':
			case 'escalation_withdrawn':
				return ChevronsUp;
			default:
				return 'assignee' in details || 'team' in details ? UserRound : Pencil;
		}
	}
	const SEGMENTS =
		'inline-flex items-center gap-0.5 rounded-control border border-border-strong bg-surface p-0.5';
	const SEGMENT =
		'inline-flex h-7 items-center gap-1 rounded-sm px-2.5 text-xs font-medium transition-colors';
	const SEGMENT_ON = 'bg-surface-sunken text-fg shadow-[inset_0_0_0_1px_var(--color-border)]';
	const SEGMENT_OFF = 'text-fg-muted hover:text-fg';

	function errorsOf(
		key: 'properties' | 'status' | 'note' | 'edit' | 'link' | 'merge' | 'time' | 'appointment'
	): Record<string, string> {
		const part = form?.[key] as { errors?: Record<string, string> } | undefined;
		return part?.errors ?? {};
	}

	const saved =
		(done: string | (() => string), after?: () => void): SubmitFunction =>
		({ formElement }) =>
		async ({ result, update }) => {
			await update({ reset: false });
			if (result.type === 'success') {
				toast.push({ title: typeof done === 'function' ? done() : done, tone: 'success' });
				after?.();
				if (formElement.dataset.reset !== undefined) formElement.reset();
			} else if (result.type === 'failure') {
				const failed = result.data as Record<string, { message?: string }> | undefined;
				const message = Object.values(failed ?? {})[0]?.message;
				if (message) toast.push({ title: message, tone: 'danger' });
			}
		};

	const when = (iso: string) => new Date(iso).toLocaleString();

	// The project it's about (sc-245): picking one in the finder relates it.
	let projectText = $state('');
	let projectPicked = $state('');
	let projectForm: HTMLFormElement | undefined = $state();
	async function pickProject(found: { id: string }) {
		projectPicked = found.id;
		await tick();
		projectForm?.requestSubmit();
	}

	// Where the ticket is in its life, by status category.
	const STAGES = [
		{ key: 'new', label: 'New' },
		{ key: 'open', label: 'In Progress' },
		{ key: 'pending', label: 'Waiting' },
		{ key: 'resolved', label: 'Resolved' },
		{ key: 'closed', label: 'Closed' }
	];
	let stage = $derived(STAGES.findIndex((s) => s.key === ticket.statusCategory));

	// The resolution clock, short, for the header.
	let now = $state(Date.now());
	$effect(() => {
		const timer = setInterval(() => (now = Date.now()), 30_000);
		return () => clearInterval(timer);
	});
	let slaChip = $derived.by(() => {
		if (!ticket.resolutionDueAt || ticket.resolutionMet != null) return null;
		if (ticket.slaPaused) return { text: 'SLA paused', tone: 'neutral' as const };
		const left = new Date(ticket.resolutionDueAt).getTime() - now;
		const mins = Math.round(Math.abs(left) / 60_000);
		const span =
			mins >= 1440
				? `${Math.round(mins / 1440)}d`
				: `${Math.floor(mins / 60)}:${String(mins % 60).padStart(2, '0')}`;
		const tone = clockTone(clockUsed({ from: ticket.createdAt, due: ticket.resolutionDueAt }, now));
		return {
			text: left < 0 ? `SLA breached ${span} ago` : `SLA ${span} left`,
			tone:
				tone === 'danger'
					? ('danger' as const)
					: tone === 'warn'
						? ('warning' as const)
						: ('success' as const)
		};
	});

	function initials(name: string) {
		return name
			.split(/\s+/)
			.filter(Boolean)
			.slice(0, 2)
			.map((w) => w.charAt(0).toUpperCase())
			.join('');
	}
	const textarea =
		'w-full rounded-control border border-border-strong bg-surface px-3 py-2 text-sm text-fg disabled:opacity-50';

	// The side panel (properties, SLA, time…) on wide screens: open unless
	// this browser closed it.
	const PANEL_KEY = 'huxley.ticket.panel';
	let panelOpen = $state(true);
	onMount(() => {
		try {
			panelOpen = localStorage.getItem(PANEL_KEY) !== 'closed';
		} catch {
			// Storage blocked: keep it open.
		}
	});
	// How you lay the page out (sc-184): the order of the side panel's
	// sections and the main column's cards, which are hidden, and which side
	// panel sections are collapsed. Kept for you on the server, for every
	// ticket; read once, as navigating between tickets keeps this page.
	let layout: TicketLayout = $state(normalize(untrack(() => data.layout)));
	let customizing = $state(false);
	let requiring = $state(false);
	let saving: Promise<void> = Promise.resolve();
	/** Shows `next` (the default when null) and saves it, one save at a time. */
	function saveLayout(next: TicketLayout | null) {
		layout = next ?? defaultLayout();
		const init: RequestInit = next
			? {
					method: 'PUT',
					headers: { 'content-type': 'application/json' },
					body: JSON.stringify({ value: next })
				}
			: { method: 'DELETE' };
		saving = saving.then(async () => {
			try {
				const res = await fetch(`/profile/ui-preferences/${LAYOUT_KEY}`, init);
				if (!res.ok) throw new Error(String(res.status));
			} catch {
				toast.push({ title: 'Couldn’t save your layout.', tone: 'danger' });
			}
		});
	}
	function toggleSection(id: string) {
		const open = !layout.collapsed.includes(id);
		saveLayout({ ...layout, collapsed: toggled(layout.collapsed, id, open) });
	}
	const SIDEBAR_LABELS = new Map(SIDEBAR_SECTIONS.map((s) => [s.id, s.label]));
	// Sections only some tickets have; the rest are always there.
	let applies: Record<string, boolean> = $derived({
		recommendations:
			canWrite &&
			(data.recommendations.length > 0 || !!data.requirements) &&
			ticket.statusCategory !== 'resolved' &&
			ticket.statusCategory !== 'closed',
		sla: !!ticket.slaPolicy,
		project: !!data.project,
		problem: !!data.problem,
		change: !!data.change,
		assets: !!data.assets,
		parts: !!data.parts,
		expenses: !!data.expenses,
		csat: !!data.csat,
		sentiment: data.sentiment.length > 0,
		knowledge: !!data.knowledge
	});
	const shows = (id: string) => !layout.hidden.includes(id) && applies[id] !== false;
	let sidebarShown = $derived(layout.sidebar.filter(shows));
	let centerShown = $derived(layout.center.filter(shows));
	let centerAbove = $derived(centerShown.slice(0, centerShown.indexOf('conversation')));
	let centerBelow = $derived(centerShown.slice(centerShown.indexOf('conversation') + 1));

	function togglePanel() {
		panelOpen = !panelOpen;
		try {
			localStorage.setItem(PANEL_KEY, panelOpen ? 'open' : 'closed');
		} catch {
			// Storage blocked: it just won't be remembered.
		}
	}
</script>

<PageTitle title={`${ticket.reference} ${ticket.title} · Tickets`} />

<div class="flex min-h-0 flex-1 flex-col lg:h-[calc(100dvh-3.5rem)] lg:flex-none">
	<EditorHeader
		section="Tickets"
		sectionHref={resolve('/(app)/tickets')}
		crumbs={[]}
		name={ticket.title}
		itemKey={ticket.reference}
		renameLabel="Edit the title and description"
		onrename={canWrite ? () => (editing = true) : undefined}
	>
		{#snippet badges()}
			<Badge tone={categoryTone(ticket.statusCategory)}>{ticket.statusName}</Badge>
			<Badge tone={priority.tone}>{priority.label}</Badge>
			{#if slaChip}
				<Badge tone={slaChip.tone}>
					<span class="size-1.5 rounded-full bg-current" aria-hidden="true"></span>
					<span class="font-mono tabular-nums">{slaChip.text}</span>
				</Badge>
			{/if}
		{/snippet}
		{#snippet actions()}
			{#if canWrite}
				{#if ticket.assigneeUserId !== data.user.id}
					<form method="POST" action="?/assign" use:enhance={saved('Assigned to you.')}>
						<input type="hidden" name="version" value={ticket.version} />
						<input type="hidden" name="userId" value={data.user.id} />
						<Button type="submit" size="sm" variant="primary">Assign to Me</Button>
					</form>
				{/if}
				{#if data.user.grantedPermissions.includes('ai:use')}
					<Button
						size="sm"
						variant="secondary"
						href="{resolve('/(app)/assistant')}?ticket={ticket.id}"
					>
						<Sparkles size={15} /> Ask the Assistant
					</Button>
				{/if}
			{/if}
			<!-- Actions on the whole ticket (sc-264). Escalate has its own
			     permissions (ticket:escalate, or ticket:write to ask), not
			     ticket:write alone: it shows only what the API allows. Anyone
			     who can read the ticket may download it (ticket:read). -->
			<DropdownMenu.Root>
				<DropdownMenu.Trigger
					class="inline-flex h-8 items-center justify-center gap-1.5 rounded-control border border-border-strong bg-surface px-3 text-sm font-medium text-fg transition-colors hover:bg-surface-sunken data-[state=open]:bg-surface-sunken"
				>
					Actions <ChevronDown size={15} aria-hidden="true" />
				</DropdownMenu.Trigger>
				<DropdownMenu.Portal>
					<DropdownMenu.Content
						align="end"
						sideOffset={4}
						class="z-50 flex min-w-48 flex-col rounded-card border border-border-strong bg-surface-raised p-1.5 shadow-overlay outline-none"
					>
						{#if escalating}
							<DropdownMenu.Item class={menuItem()} onSelect={() => (escalateOpen = true)}>
								<ChevronsUp size={15} class="text-fg-subtle" />
								{escalating === 'escalate' ? 'Escalate' : 'Request Escalation'}
							</DropdownMenu.Item>
						{/if}
						{#if canMerge}
							<DropdownMenu.Item class={menuItem()} onSelect={() => (merging = true)}>
								<Merge size={15} class="text-fg-subtle" /> Merge
							</DropdownMenu.Item>
						{/if}
						<DropdownMenu.Item class={menuItem()}>
							{#snippet child({ props })}
								<a {...props} href="{resolve('/(app)/tickets/[id]', { id: ticket.id })}/pdf">
									<Download size={15} class="text-fg-subtle" /> Download PDF
								</a>
							{/snippet}
						</DropdownMenu.Item>
					</DropdownMenu.Content>
				</DropdownMenu.Portal>
			</DropdownMenu.Root>
			<button
				type="button"
				class="grid size-9 place-items-center rounded-control text-fg-muted hover:bg-surface-sunken hover:text-fg"
				aria-label="Customize Layout"
				title="Customize Layout"
				onclick={() => (customizing = true)}
			>
				<LayoutPanelLeft size={18} />
			</button>
			<button
				type="button"
				class="hidden size-9 place-items-center rounded-control text-fg-muted hover:bg-surface-sunken hover:text-fg lg:grid"
				aria-label={panelOpen ? 'Hide the side panel' : 'Show the side panel'}
				aria-expanded={panelOpen}
				aria-controls="ticket-panel"
				title={panelOpen ? 'Hide the side panel' : 'Show the side panel'}
				onclick={togglePanel}
			>
				{#if panelOpen}<PanelRightClose size={18} />{:else}<PanelRightOpen size={18} />{/if}
			</button>
		{/snippet}
	</EditorHeader>

	<div
		class="grid min-h-0 flex-1 grid-cols-1 lg:grid-rows-[minmax(0,1fr)] {panelOpen
			? 'lg:grid-cols-[minmax(0,1fr)_24rem]'
			: ''}"
	>
		<!-- Both panes scroll, and are `relative` so absolutely placed things in
		     them (sr-only labels) are clipped by them: otherwise they're placed
		     against the page, far down the thread, and the whole page scrolls. -->
		<div
			class="relative flex min-w-0 flex-col gap-6 overflow-y-auto px-4 py-5 md:px-6"
			data-testid="ticket-conversation"
		>
			{#if viewers.length > 0}
				<p
					class="flex items-center gap-2 text-sm text-fg-muted"
					aria-live="polite"
					data-testid="presence"
				>
					<span
						class="size-2 rounded-full {viewers.some((v) => v.typing)
							? 'bg-warning'
							: 'bg-success'}"
						aria-hidden="true"
					></span>
					{describePresence(viewers)}
				</p>
			{/if}

			{#if ticket.mergedIntoId}
				<div
					role="status"
					class="rounded-card border border-border bg-surface-sunken p-4 text-sm text-fg"
				>
					Merged into
					<a
						href={resolve('/(app)/tickets/[id]', { id: ticket.mergedIntoId })}
						class="font-medium text-accent hover:underline"
					>
						{ticket.mergedIntoReference}
					</a>. Its conversation continues there.
				</div>
			{/if}

			<EscalationBanner escalation={data.escalation} userId={data.user.id} />

			<Card title="Description">
				{#if ticket.description}
					<p class="text-sm break-words whitespace-pre-wrap text-fg">{ticket.description}</p>
				{:else}
					<p class="text-sm text-fg-muted">No description.</p>
				{/if}
			</Card>

			{#each centerAbove as id (id)}
				{@render centerCard(id)}
			{/each}

			<section aria-label="Conversation" class="flex flex-col gap-3">
				<div class="flex flex-wrap items-center justify-between gap-2">
					<h2 class="text-sm font-semibold text-fg">Conversation</h2>
					<div class="flex flex-wrap items-center gap-2">
						<div role="group" aria-label="Show" class={SEGMENTS}>
							{#each SHOWS as s (s.value)}
								<button
									type="button"
									class="{SEGMENT} {show === s.value ? SEGMENT_ON : SEGMENT_OFF}"
									aria-pressed={show === s.value}
									onclick={() => (show = s.value)}
								>
									{s.label}
								</button>
							{/each}
						</div>
						<div role="group" aria-label="Order" class={SEGMENTS}>
							{#each ORDERS as o (o.value)}
								<button
									type="button"
									class="{SEGMENT} {order === o.value ? SEGMENT_ON : SEGMENT_OFF}"
									aria-pressed={order === o.value}
									onclick={() => setOrder(o.value)}
								>
									{#if o.value === 'oldest'}<ArrowDownNarrowWide
											size={13}
											aria-hidden="true"
										/>{:else}<ArrowUpNarrowWide size={13} aria-hidden="true" />{/if}
									{o.label}
								</button>
							{/each}
						</div>
					</div>
				</div>

				<!-- Newest first, the reply box leads: it's where the next entry goes. -->
				{#if order === 'newest'}{@render composer()}{/if}

				<ol class="flex flex-col gap-2" aria-label="Conversation entries" data-order={order}>
					{#each shown as entry ('note' in entry ? entry.note.id : entry.change.id)}
						{#if 'note' in entry}
							{@render messageCard(entry.note)}
						{:else}
							{@render activityRow(entry.change)}
						{/if}
					{:else}
						<li class="px-1 py-2 text-sm text-fg-muted">
							{show === 'messages' ? 'No messages yet.' : 'Nothing has happened yet.'}
						</li>
					{/each}
				</ol>

				{#if order === 'oldest'}{@render composer()}{/if}
			</section>

			<div class="grid gap-6 xl:grid-cols-2">
				{#each centerBelow as id (id)}
					{@render centerCard(id)}
				{/each}
			</div>
		</div>

		<aside
			id="ticket-panel"
			class="relative flex min-h-0 flex-col overflow-y-auto border-t border-border bg-surface px-[18px] pt-4 pb-5 lg:border-t-0 lg:border-l {panelOpen
				? ''
				: 'lg:hidden'}"
			aria-label="Ticket properties"
		>
			<div class="flex flex-col gap-6">
				{#each sidebarShown as id (id)}
					{@const open = !layout.collapsed.includes(id)}
					{@const gap = id === 'status' || id === 'properties' ? 'gap-3' : 'gap-2'}
					<section
						class="flex flex-col {gap} border-t border-border pt-5 first:border-t-0 first:pt-0"
						data-section={id}
					>
						<h2>
							<button
								type="button"
								class="flex w-full items-center justify-between gap-2 rounded-control text-left text-[11px] font-bold tracking-[0.07em] text-fg-subtle uppercase hover:text-fg"
								aria-expanded={open}
								aria-controls="ticket-section-{id}"
								onclick={() => toggleSection(id)}
							>
								{SIDEBAR_LABELS.get(id) ?? id}
								<ChevronDown
									size={14}
									aria-hidden="true"
									class="shrink-0 transition-transform {open ? '' : '-rotate-90'}"
								/>
							</button>
						</h2>
						<div
							id="ticket-section-{id}"
							class="{open ? 'flex' : 'hidden'} flex-col {gap}"
							hidden={!open}
						>
							{@render sidebarBody(id)}
						</div>
					</section>
				{/each}
			</div>
		</aside>
	</div>
</div>

{#snippet composer()}
	{#if canWrite}
		<form
			method="POST"
			action="?/note"
			class="flex flex-col gap-3 rounded-card border border-border bg-surface p-4"
			data-reset
			use:enhance={saved(() => (noteKind === 'internal' ? 'Note added.' : 'Reply added.'))}
		>
			<fieldset class="flex gap-4">
				<legend class="sr-only">Kind of note</legend>
				{#each NOTE_KINDS as kind (kind.value)}
					<label class="flex items-center gap-2 text-sm font-medium text-fg">
						<input type="radio" name="kind" value={kind.value} bind:group={noteKind} />
						{kind.label}
					</label>
				{/each}
			</fieldset>
			{#if data.responses.length > 0}
				<div class="flex items-center gap-2 text-sm text-fg-muted">
					<label for="insert-response">Insert a response</label>
					<select
						id="insert-response"
						class="h-8 rounded-control border border-border-strong bg-surface px-2 text-sm text-fg"
						value=""
						onchange={(e) => {
							insert(e.currentTarget.value);
							e.currentTarget.value = '';
						}}
					>
						<option value="">Choose…</option>
						{#each data.responses as r (r.id)}
							<option value={r.id}>
								{r.category ? `${r.category} · ${r.name}` : r.name}
							</option>
						{/each}
					</select>
				</div>
			{/if}
			<label for="note-body" class="sr-only">
				{noteKind === 'internal' ? 'Internal note' : 'Reply'}
			</label>
			<textarea
				oninput={noteTyped}
				bind:this={noteBox}
				id="note-body"
				name="body"
				rows="4"
				required
				class={textarea}
				placeholder={NOTE_KINDS.find((k) => k.value === noteKind)?.hint}></textarea>
			{#if errorsOf('note').body}
				<p class="text-sm text-danger">{errorsOf('note').body}</p>
			{/if}
			<div class="flex justify-end gap-2">
				{#if data.secretLinks}
					<Button onclick={() => (secretOpen = true)}><KeyRound size={16} /> Secret Link</Button>
					<Button onclick={() => (requestOpen = true)}>
						<LockKeyhole size={16} /> Request a Secret
					</Button>
				{/if}
				<Button type="submit" variant="primary">
					{#if noteKind === 'internal'}<Lock size={16} /> Add Note{:else}<MessageSquare size={16} /> Reply{/if}
				</Button>
			</div>
		</form>
	{/if}
{/snippet}

{#if data.secretLinks}
	<SecretLinkDialog
		bind:open={secretOpen}
		settings={data.secretLinks}
		orgId={ticket.orgId}
		ticketId={ticket.id}
		contact={ticket.requesterId
			? { id: ticket.requesterId, name: ticket.requesterName ?? 'the requester' }
			: undefined}
		initialLabel={ticket.reference}
		insertLabel="Insert Link"
		onCreated={insertLink}
	/>
	<SecretRequestDialog
		bind:open={requestOpen}
		settings={data.secretLinks}
		orgId={ticket.orgId}
		ticketId={ticket.id}
		contact={ticket.requesterId
			? { id: ticket.requesterId, name: ticket.requesterName ?? 'the requester' }
			: undefined}
		initialLabel={ticket.reference}
		insertLabel="Insert Link"
		onCreated={insertLink}
	/>
{/if}

{#snippet messageCard(note: Note)}
	{@const voice = voiceOf(note)}
	{@const v = VOICES[voice]}
	{@const who = note.authorName ?? note.authorContactName ?? note.authorEmail ?? 'Someone'}
	<li class="rounded-card border border-l-4 border-border px-4 py-3 {v.card}" data-voice={voice}>
		<div class="flex flex-wrap items-center gap-x-2 gap-y-1 text-[13px] text-fg-subtle">
			<span
				class="grid size-7 shrink-0 place-items-center rounded-full text-[11px] font-bold {voice ===
				'client'
					? 'bg-cat-teal text-surface'
					: 'bg-accent text-accent-fg'}"
				aria-hidden="true"
			>
				{initials(who)}
			</span>
			<span class="font-bold text-fg">{who}</span>
			<span
				class="inline-flex items-center gap-1 rounded-full px-2 py-0.5 text-xs font-medium {v.badge}"
			>
				<v.icon size={12} aria-hidden="true" />
				{v.label}
			</span>
			{#if note.emailId}<Badge tone="neutral"><Mail size={12} /> By email</Badge>{/if}
			<time class="ml-auto text-xs" datetime={note.createdAt} title={when(note.createdAt)}>
				{ago(note.createdAt)}
			</time>
		</div>
		<p class="mt-2 max-w-[70ch] text-sm/relaxed break-words whitespace-pre-wrap text-fg">
			{note.body}
		</p>
		{#if note.emailedAt}
			<p class="mt-2 text-xs text-fg-muted">
				Emailed to {note.emailedTo} · {ago(note.emailedAt)}
			</p>
		{:else if note.emailError}
			<p class="mt-2 text-xs text-danger">
				Couldn’t email {note.emailedTo}: {note.emailError}
			</p>
		{/if}
	</li>
{/snippet}

{#snippet activityRow(change: Change)}
	{@const Icon = changeIcon(change)}
	<!-- Something done to the ticket: one compact line. Without an actor it
	     was the engine: a workflow, a schedule or an integration. -->
	<li class="flex items-start gap-2.5 px-1 py-0.5 text-xs text-fg-muted" data-kind="activity">
		{#if change.actorName}
			<span
				class="grid size-6 shrink-0 place-items-center rounded-full border border-border bg-surface-sunken text-fg-subtle"
				aria-hidden="true"
			>
				<Icon size={13} />
			</span>
		{:else}
			<span class="grid size-6 shrink-0 place-items-center"><HuxleyMark size={22} /></span>
		{/if}
		<span class="min-w-0 flex-1 pt-1">
			<span class="font-semibold text-fg">{change.actorName ?? 'Huxley'}</span>
			{describe(change.kind, change.details, statusName)}
		</span>
		<time class="shrink-0 pt-1 text-xs text-fg-subtle" datetime={change.at} title={when(change.at)}>
			{ago(change.at)}
		</time>
	</li>
{/snippet}

{#snippet sidebarBody(id: string)}
	{#if id === 'status'}
		{#if stage >= 0}
			<!-- Labels come from CSS, so they don't repeat the status for assistive tech. -->
			<div class="grid grid-cols-5 gap-[3px]" role="img" aria-label="Stage: {STAGES[stage]?.label}">
				{#each STAGES as s, i (s.key)}
					<span
						data-label={s.label}
						class="stage truncate px-1 py-1 text-center text-[9.5px] font-bold uppercase first:rounded-l-md last:rounded-r-md {i <
						stage
							? 'bg-fg-muted text-surface'
							: i === stage
								? 'bg-accent text-accent-fg'
								: 'bg-surface-sunken text-fg-subtle'}"
					></span>
				{/each}
			</div>
		{/if}
		<form
			method="POST"
			action="?/status"
			class="flex flex-col gap-3"
			use:enhance={saved('Status changed.')}
		>
			<input type="hidden" name="version" value={ticket.version} />
			<Field label="Status" for="status" error={errorsOf('status').status}>
				<Select
					id="status"
					name="status"
					bind:value={status}
					disabled={!canWrite}
					options={nextStatuses.map((s) => ({ value: s.key, label: s.name }))}
				/>
			</Field>
			{#if needsResolution}
				<Field label="Resolution" for="resolution" error={errorsOf('status').resolution}>
					<textarea
						id="resolution"
						name="resolution"
						rows="3"
						required
						class={textarea}
						placeholder="How was it resolved?"></textarea>
				</Field>
			{/if}
			{#if canWrite}
				<Button type="submit" variant="primary" disabled={status === ticket.statusKey}>
					Change Status
				</Button>
			{/if}
		</form>
	{:else if id === 'properties'}
		<form
			method="POST"
			action="?/properties"
			class="flex flex-col gap-3"
			use:enhance={saved('Ticket saved.')}
		>
			<input type="hidden" name="version" value={ticket.version} />
			<Field label="Assignee" for="assignee" error={errorsOf('properties').assigneeUserId}>
				<Select
					id="assignee"
					name="assignee"
					bind:value={assignee}
					disabled={!canWrite}
					options={assigneeOptions}
				/>
			</Field>
			<Field label="Queue" for="queueId" error={errorsOf('properties').queueId}>
				<Select
					id="queueId"
					name="queueId"
					value={ticket.queueId ?? ''}
					disabled={!canWrite}
					options={[
						{ value: '', label: 'None' },
						...data.queues.map((q) => ({ value: q.id, label: q.name }))
					]}
				/>
			</Field>
			<Field label="Requester" for="requesterId" error={errorsOf('properties').requesterId}>
				<Select
					id="requesterId"
					name="requesterId"
					value={ticket.requesterId ?? ''}
					disabled={!canWrite}
					options={[
						{ value: '', label: 'None' },
						...data.contacts.map((c) => ({ value: c.id, label: c.name }))
					]}
				/>
			</Field>
			<div class="grid grid-cols-2 gap-3">
				<Field label="Impact" for="impact">
					<Select
						id="impact"
						name="impact"
						value={String(ticket.impact)}
						disabled={!canWrite}
						options={[...LEVELS]}
					/>
				</Field>
				<Field label="Urgency" for="urgency">
					<Select
						id="urgency"
						name="urgency"
						value={String(ticket.urgency)}
						disabled={!canWrite}
						options={[...LEVELS]}
					/>
				</Field>
			</div>
			<Field
				label="Priority"
				for="priority"
				hint={ticket.priorityOverridden
					? 'Chosen instead of impact and urgency.'
					: `Works out to ${priority.label}.`}
			>
				<Select
					id="priority"
					name="priority"
					value={ticket.priorityOverridden ? ticket.priority : ''}
					disabled={!canWrite}
					options={[
						{ value: '', label: 'From impact and urgency' },
						...PRIORITIES.map((p) => ({ value: p.value, label: p.label }))
					]}
				/>
			</Field>
			{#if canWrite}<Button type="submit">Save</Button>{/if}
		</form>
	{:else if id === 'recommendations'}
		{#if data.requirements}
			<div class="flex items-start justify-between gap-2 text-xs text-fg-muted">
				<span>
					{data.requirements.current.length > 0
						? `This ticket requires ${data.requirements.current
								.map((r) => (r.certificationId ? r.name : `${r.name} (level ${r.minLevel})`))
								.join(', ')}, on top of its queue and type.`
						: 'Needs only what its queue and type require.'}
				</span>
				<Button size="sm" variant="ghost" onclick={() => (requiring = true)}>Requirements</Button>
			</div>
		{/if}
		<ul class="flex flex-col gap-3" aria-label="Recommended people">
			{#each data.recommendations as r (r.userId)}
				<li class="flex flex-col gap-1">
					<div class="flex items-center justify-between gap-2">
						<span class="font-medium text-fg">{r.name}</span>
						<span class="flex items-center gap-2">
							<span class="text-xs text-fg-muted tabular-nums" title="Out of 100">
								{r.score}
							</span>
							{#if !r.assigned}
								<form method="POST" action="?/assign" use:enhance={saved(`Assigned to ${r.name}.`)}>
									<input type="hidden" name="version" value={ticket.version} />
									<input type="hidden" name="userId" value={r.userId} />
									<Button type="submit" variant="ghost" aria-label="Assign to {r.name}">
										Assign
									</Button>
								</form>
							{/if}
						</span>
					</div>
					<ul class="text-xs text-fg-muted">
						{#each r.reasons as why (why)}<li>{why}</li>{/each}
						{#each r.cautions as caution (caution)}<li class="text-warning">
								{caution}
							</li>{/each}
					</ul>
				</li>
			{/each}
		</ul>
	{:else if id === 'sla'}
		<p class="text-[13px] text-fg-muted">{ticket.slaPolicy}</p>
		{#if clocks.length === 0}
			<p class="text-sm text-fg-muted">No targets for {priority.short}.</p>
		{:else}
			<dl class="flex flex-col gap-2 text-sm">
				{#each clocks as clock (clock.label)}
					<div class="flex items-center justify-between gap-3">
						<dt class="text-fg-muted">{clock.label}</dt>
						<dd><Badge tone={clock.tone}>{clock.text}</Badge></dd>
					</div>
				{/each}
			</dl>
		{/if}
	{:else if id === 'details'}
		<dl class="grid grid-cols-[auto_1fr] gap-x-4 gap-y-2 text-sm">
			<dt class="text-fg-muted">Client</dt>
			<dd class="min-w-0 truncate">
				<a
					href={resolve('/(app)/clients/[id]', { id: ticket.orgId })}
					class="text-accent hover:underline"
				>
					{ticket.orgName}
				</a>
			</dd>
			<dt class="text-fg-muted">Type</dt>
			<dd>{ticket.typeName}</dd>
			{#if data.escalation?.hasTiers}
				<dt class="text-fg-muted">Tier</dt>
				<dd>{ticket.tierName ?? 'None'}</dd>
			{/if}
			<dt class="text-fg-muted">Requester</dt>
			<dd class="min-w-0 truncate">
				{#if ticket.requesterId}
					<a
						href={resolve('/(app)/contacts/[id]', { id: ticket.requesterId })}
						class="text-accent hover:underline"
					>
						{ticket.requesterName ?? 'Contact'}
					</a>
					{#if ticket.requesterEmail}<span class="block truncate text-fg-muted">
							{ticket.requesterEmail}
						</span>{/if}
				{:else}
					<span class="text-fg-muted">None</span>
				{/if}
			</dd>
			<dt class="text-fg-muted">Received by</dt>
			<dd>{SOURCES.find((s) => s.value === ticket.source)?.label ?? ticket.source}</dd>
			<dt class="text-fg-muted">Created</dt>
			<dd title={when(ticket.createdAt)}>{ago(ticket.createdAt)}</dd>
			<dt class="text-fg-muted">First response</dt>
			<dd>
				{#if ticket.firstResponseAt}<span title={when(ticket.firstResponseAt)}>
						{ago(ticket.firstResponseAt)}
					</span>{:else}<span class="text-fg-muted">Not yet</span>{/if}
			</dd>
			{#if ticket.resolvedAt}
				<dt class="text-fg-muted">Resolved</dt>
				<dd title={when(ticket.resolvedAt)}>{ago(ticket.resolvedAt)}</dd>
			{/if}
			{#if ticket.closedAt}
				<dt class="text-fg-muted">Closed</dt>
				<dd title={when(ticket.closedAt)}>{ago(ticket.closedAt)}</dd>
			{/if}
		</dl>
	{:else if id === 'time'}
		{#if data.time.length > 0}
			<p class="text-[13px] text-fg-muted">
				{formatDuration(data.time.reduce((n, e) => n + e.minutes, 0))} logged
			</p>
		{/if}
		{#if data.time.length === 0}
			<p class="text-sm text-fg-muted">None logged.</p>
		{:else}
			<ul class="flex flex-col gap-2" aria-label="Time entries">
				{#each data.time as entry (entry.id)}
					{@const covered = coverageOf.get(entry.id)}
					<li class="flex items-start justify-between gap-2 text-sm">
						<div class="min-w-0">
							<p class="text-fg">
								{formatDuration(entry.minutes)} · {entry.workTypeName}
								{#if !entry.billable}<span class="text-xs text-fg-muted">
										(not billable)
									</span>{/if}
							</p>
							<p class="text-xs text-fg-muted">
								{entry.userName} · {entry.workedOn}{entry.notes ? ` · ${entry.notes}` : ''}
							</p>
							{#if covered}
								<p class="mt-0.5 flex flex-wrap items-center gap-1 text-xs text-fg-muted">
									<Badge tone={OUTCOME[covered.outcome].tone}>
										{OUTCOME[covered.outcome].label}
									</Badge>
									{#if covered.agreementName}<span>{covered.agreementName}</span>{/if}
									{#if covered.billableMinutes > 0}
										<span>
											· {formatDuration(covered.billableMinutes)} billable{covered.amount &&
											covered.currency
												? ` (${covered.amount} ${covered.currency})`
												: ''}
										</span>
									{/if}
								</p>
							{/if}
						</div>
						{#if entry.userId === data.user.id}
							<form method="POST" action="?/deleteTime" use:enhance={saved('Time deleted.')}>
								<input type="hidden" name="id" value={entry.id} />
								<button
									type="submit"
									class="rounded-control p-1 text-fg-muted hover:bg-surface-sunken hover:text-fg"
									aria-label={`Delete ${formatDuration(entry.minutes)} on ${entry.workedOn}`}
								>
									<X size={14} />
								</button>
							</form>
						{/if}
					</li>
				{/each}
			</ul>
		{/if}
		{#if canWrite && data.workTypes.length > 0}
			<form
				method="POST"
				action="?/logTime"
				class="mt-3 flex flex-col gap-2 border-t border-border pt-3"
				data-reset
				use:enhance={saved('Time logged.', () => (timeSpent = ''))}
			>
				<div class="grid grid-cols-2 gap-2">
					<Input
						name="duration"
						aria-label="Time spent"
						placeholder="e.g. 45m, 1h 30m"
						required
						bind:value={timeSpent}
					/>
					<Input name="workedOn" type="date" aria-label="Worked on" value={today} />
				</div>
				<Select
					name="workTypeId"
					aria-label="Work type"
					bind:value={workTypeId}
					options={data.workTypes.map((w) => ({ value: w.id, label: w.name }))}
				/>
				<Input name="notes" aria-label="Time notes" placeholder="What was done (optional)" />
				<label class="flex items-center gap-2 text-sm text-fg">
					<input type="checkbox" name="billable" bind:checked={billable} />
					Billable
				</label>
				{#if errorsOf('time').minutes || errorsOf('time').workedOn || errorsOf('time').workTypeId}
					<p class="text-sm text-danger">
						{errorsOf('time').minutes ?? errorsOf('time').workedOn ?? errorsOf('time').workTypeId}
					</p>
				{/if}
				<div class="flex items-center justify-between gap-2">
					{#if timers.running(ticket.id)}
						<Button
							size="sm"
							onclick={() => (timeSpent = formatDuration(timers.stop(ticket.id)))}
							aria-label="Stop the timer"
						>
							<Square size={12} />
							<span class="tabular-nums">{clock(timers.elapsed(ticket.id))}</span>
						</Button>
					{:else}
						<Button size="sm" onclick={() => timers.start(ticket.id)}>
							<Play size={12} /> Timer
						</Button>
					{/if}
					<Button type="submit" size="sm"><Clock size={14} /> Log Time</Button>
				</div>
			</form>
		{/if}
	{:else if id === 'appointments'}
		{#if data.appointments.length === 0}
			<p class="text-sm text-fg-muted">None booked.</p>
		{:else}
			<ul class="flex flex-col gap-2" aria-label="Appointments">
				{#each data.appointments as a (a.id)}
					<li class="flex items-start justify-between gap-2 text-sm">
						<div class="min-w-0">
							<p class="text-fg">{span(a.startsAt, a.endsAt)}</p>
							<p class="text-xs text-fg-muted">
								{a.userName}{a.notes ? ` · ${a.notes}` : ''}
							</p>
						</div>
						{#if canWrite}
							<form
								method="POST"
								action="?/cancelAppointment"
								use:enhance={saved('Appointment cancelled.')}
							>
								<input type="hidden" name="id" value={a.id} />
								<button
									type="submit"
									class="rounded-control p-1 text-fg-muted hover:bg-surface-sunken hover:text-fg"
									aria-label={`Cancel ${a.userName}, ${span(a.startsAt, a.endsAt)}`}
								>
									<X size={14} />
								</button>
							</form>
						{/if}
					</li>
				{/each}
			</ul>
		{/if}
		{#if canWrite}
			<form
				method="POST"
				action="?/book"
				class="mt-3 flex flex-col gap-2 border-t border-border pt-3"
				use:enhance={saved('Appointment booked.')}
			>
				<Select name="userId" aria-label="Who" bind:value={bookWho} options={data.people} />
				<div class="grid grid-cols-3 gap-2">
					<Input type="date" aria-label="Day" bind:value={bookDay} required />
					<Input type="time" aria-label="Starts" bind:value={bookTime} required />
					<Input aria-label="How long" placeholder="1h" bind:value={bookLength} required />
				</div>
				<Input name="notes" aria-label="Appointment notes" placeholder="Notes (optional)" />
				<input type="hidden" name="startsAt" value={bookStarts} />
				<input type="hidden" name="endsAt" value={bookEnds} />
				{#if errorsOf('appointment').startsAt || errorsOf('appointment').endsAt || errorsOf('appointment').userId}
					<p class="text-sm text-danger">
						{errorsOf('appointment').startsAt ??
							errorsOf('appointment').endsAt ??
							errorsOf('appointment').userId}
					</p>
				{/if}
				<Button type="submit" size="sm" disabled={!bookEnds}>
					<CalendarPlus size={14} /> Book
				</Button>
			</form>
		{/if}
	{:else if id === 'project'}
		{@const current = data.project?.current}
		{#if current}
			<div class="flex items-start justify-between gap-2 text-sm">
				<div class="min-w-0">
					<a
						href={resolve('/(app)/projects/[id]', { id: current.id })}
						class="block truncate text-accent hover:underline"
					>
						{current.name}
					</a>
					<p class="text-xs text-fg-muted">{labelOf(PROJECT_STATUSES, current.status)}</p>
				</div>
				{#if canWrite}
					<form
						method="POST"
						action="?/setProject"
						use:enhance={saved('Removed from the project.')}
					>
						<input type="hidden" name="version" value={ticket.version} />
						<input type="hidden" name="projectId" value="" />
						<button
							type="submit"
							class="rounded-control p-1 text-fg-muted hover:bg-surface-sunken hover:text-fg"
							aria-label={`Remove from ${current.name}`}
						>
							<X size={14} />
						</button>
					</form>
				{/if}
			</div>
		{:else if ticket.projectId}
			<p class="text-sm text-fg-muted">A project you can’t see.</p>
		{:else}
			<p class="text-sm text-fg-muted">None.</p>
		{/if}
		{#if canWrite}
			<div class="mt-1">
				<SearchField
					id="ticket-project"
					source="/projects/find"
					params={{ org: ticket.orgId, open: '1' }}
					bind:text={projectText}
					label={current ? 'Find another project' : 'Find a project'}
					placeholder={current ? 'Change the project' : `Find a ${ticket.orgName} project`}
					inline
					onpick={pickProject}
				/>
				<form
					bind:this={projectForm}
					method="POST"
					action="?/setProject"
					class="hidden"
					use:enhance={saved('Project set.', () => {
						projectText = '';
						projectPicked = '';
					})}
				>
					<input type="hidden" name="version" value={ticket.version} />
					<input type="hidden" name="projectId" value={projectPicked} />
				</form>
			</div>
		{/if}
	{:else if id === 'links'}
		{#if data.links.length === 0}
			<p class="text-sm text-fg-muted">None.</p>
		{:else}
			<ul class="flex flex-col gap-2" aria-label="Linked tickets">
				{#each data.links as link (link.id)}
					<li class="flex items-start justify-between gap-2 text-sm">
						<div class="min-w-0">
							<p class="text-xs text-fg-muted">
								{LINK_KINDS.find((k) => k.value === link.kind)?.label ?? link.kind} ·
								{link.statusName}
							</p>
							<a
								href={resolve('/(app)/tickets/[id]', { id: link.id })}
								class="block truncate text-fg hover:text-accent"
							>
								{link.reference} · {link.title}
							</a>
						</div>
						{#if canWrite}
							<form method="POST" action="?/unlink" use:enhance={saved('Unlinked.')}>
								<input type="hidden" name="otherId" value={link.id} />
								<button
									type="submit"
									class="rounded-control p-1 text-fg-muted hover:bg-surface-sunken hover:text-fg"
									aria-label={`Unlink ${link.reference}`}
								>
									<X size={14} />
								</button>
							</form>
						{/if}
					</li>
				{/each}
			</ul>
		{/if}
		{#if canWrite}
			<form
				method="POST"
				action="?/link"
				class="mt-3 flex flex-col gap-2 border-t border-border pt-3"
				data-reset
				use:enhance={saved('Linked.')}
			>
				<div class="flex gap-2">
					<Input
						name="reference"
						aria-label="Ticket to link"
						placeholder="e.g. T-1042"
						required
						class="min-w-0 flex-1"
					/>
					<Select
						name="kind"
						aria-label="Link as"
						value="related"
						options={LINK_KINDS.map(({ value, label }) => ({ value, label }))}
					/>
				</div>
				{#if errorsOf('link').reference || errorsOf('link').kind}
					<p class="text-sm text-danger">
						{errorsOf('link').reference ?? errorsOf('link').kind}
					</p>
				{/if}
				<Button type="submit" size="sm"><Link2 size={14} /> Link</Button>
			</form>
		{/if}
	{/if}
{/snippet}

{#snippet centerCard(id: string)}
	{#if id === 'problem'}
		{#if data.problem}
			<ProblemCard
				problem={data.problem}
				{canWrite}
				canDraft={data.user.grantedPermissions.includes('kb:write')}
			/>
		{/if}
	{:else if id === 'change'}
		{#if data.change}
			<ChangeCard
				change={data.change}
				questions={data.changeQuestions}
				impact={data.changeImpact}
				assets={data.changeAssets}
				{canWrite}
			/>
		{/if}
	{:else if id === 'insight'}
		<InsightCard insight={data.insight} similar={data.similar} />
	{:else if id === 'actions'}
		<ActionsCard
			actions={data.actions}
			orgId={ticket.orgId}
			ticketId={ticket.id}
			contactId={ticket.requesterId ?? undefined}
		/>
	{:else if id === 'assets'}
		{#if data.assets}
			<TicketAssetsCard assets={data.assets} />
		{/if}
	{:else if id === 'parts'}
		{#if data.parts}
			<PartsCard parts={data.parts} />
		{/if}
	{:else if id === 'expenses'}
		{#if data.expenses}
			<ExpensesCard expenses={data.expenses} />
		{/if}
	{:else if id === 'csat'}
		{#if data.csat}
			<CsatCard survey={data.csat} />
		{/if}
	{:else if id === 'sentiment'}
		{#if data.sentiment.length > 0}
			<SentimentCard entries={data.sentiment} />
		{/if}
	{:else if id === 'knowledge'}
		{#if data.knowledge}
			<KnowledgeCard knowledge={data.knowledge} />
		{/if}
	{/if}
{/snippet}

{#if data.requirements}
	<RequirementsDialog
		bind:open={requiring}
		title="What This Ticket Requires"
		targetId={ticket.id}
		current={data.requirements.current}
		skills={data.requirements.skills}
		certifications={data.requirements.certifications}
	/>
{/if}

<Dialog bind:open={customizing} title="Customize Layout" size="wide">
	<div class="flex flex-col gap-5">
		<p class="text-sm text-fg-muted">
			Arrange every ticket's page: drag sections or use the arrows to move them, and hide the ones
			you don't need. The description always comes first. Your layout follows you to any device.
		</p>
		<div class="grid gap-6 md:grid-cols-2">
			<SectionOrder
				label="Main Column"
				sections={CENTER_SECTIONS}
				order={layout.center}
				hidden={layout.hidden}
				onchange={(center: string[], hidden: string[]) => saveLayout({ ...layout, center, hidden })}
			/>
			<SectionOrder
				label="Side Panel"
				sections={SIDEBAR_SECTIONS}
				order={layout.sidebar}
				hidden={layout.hidden}
				onchange={(sidebar: string[], hidden: string[]) =>
					saveLayout({ ...layout, sidebar, hidden })}
			/>
		</div>
		<div class="flex justify-between gap-2">
			<Button onclick={() => saveLayout(null)}>Reset to Default</Button>
			<Button variant="primary" onclick={() => (customizing = false)}>Done</Button>
		</div>
	</div>
</Dialog>

<Dialog bind:open={editing} title="Edit Ticket">
	<form
		method="POST"
		action="?/edit"
		class="flex flex-col gap-4"
		use:enhance={saved('Ticket saved.', () => (editing = false))}
	>
		<input type="hidden" name="version" value={ticket.version} />
		<Field label="Title" for="edit-title" error={errorsOf('edit').title}>
			<Input id="edit-title" name="title" required maxlength={300} value={ticket.title} />
		</Field>
		<Field label="Description" for="edit-description" error={errorsOf('edit').description}>
			<textarea id="edit-description" name="description" rows="8" class={textarea}
				>{ticket.description}</textarea
			>
		</Field>
		<div class="flex justify-end gap-2">
			<Button onclick={() => (editing = false)}>Cancel</Button>
			<Button type="submit" variant="primary">Save</Button>
		</div>
	</form>
</Dialog>

<EscalateDialog
	escalation={data.escalation}
	reference={ticket.reference}
	bind:open={escalateOpen}
/>

<Dialog bind:open={merging} title={`Merge ${ticket.reference} into Another Ticket`}>
	<form method="POST" action="?/merge" class="flex flex-col gap-4" use:enhance={saved('Merged.')}>
		<p class="text-sm text-fg-muted">
			Its notes, attachments and emails move to the other ticket of {ticket.orgName}, and this one
			is closed. Replies to it will go there too.
		</p>
		<Field label="Merge into" for="merge-into" error={errorsOf('merge').into}>
			<Input id="merge-into" name="into" required placeholder="e.g. T-1042" />
		</Field>
		<div class="flex justify-end gap-2">
			<Button onclick={() => (merging = false)}>Cancel</Button>
			<Button type="submit" variant="primary">Merge</Button>
		</div>
	</form>
</Dialog>

<style>
	.stage::before {
		content: attr(data-label);
	}
</style>
