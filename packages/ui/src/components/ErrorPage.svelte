<script lang="ts" module>
	/** What each status means to the person who hit it. */
	const COPY: Record<number, { title: string; description: string }> = {
		400: {
			title: "That request didn't work",
			description: "Something about it wasn't right. Go back and try again."
		},
		401: {
			title: 'Your session has ended',
			description: 'Sign in again to carry on where you left off.'
		},
		403: {
			title: "You don't have access to this",
			description: "Your role doesn't include this page. Ask an administrator if you need it."
		},
		404: {
			title: 'Page not found',
			description:
				'It may have moved or been removed, or the link may be wrong. Check the address, or go back.'
		},
		408: {
			title: 'That took too long',
			description: 'The server gave up waiting. Try again.'
		},
		413: {
			title: 'That was too large',
			description: 'The file or form was bigger than this server accepts.'
		},
		429: {
			title: 'Too many requests',
			description: 'Wait a minute, then try again.'
		},
		500: {
			title: 'Something went wrong',
			description:
				"It's not you: something failed on our side. Try again. If it keeps happening, share the reference below with support."
		},
		502: {
			title: "The server isn't answering",
			description: 'It may be restarting or being updated. Try again in a moment.'
		}
	};
	COPY[503] = COPY[502];
	COPY[504] = COPY[502];

	/** Framework messages that only repeat the status: not worth showing. */
	const GENERIC = new Set([
		'Bad Request',
		'Unauthorized',
		'Forbidden',
		'Not Found',
		'Method Not Allowed',
		'Payload Too Large',
		'Content Too Large',
		'Too Many Requests',
		'Internal Error',
		'Internal Server Error',
		'Bad Gateway',
		'Service Unavailable',
		'Gateway Timeout'
	]);

	/** The title and description for a status. */
	export function errorCopy(status: number): { title: string; description: string } {
		return (
			COPY[status] ??
			(status >= 500
				? COPY[500]
				: { title: "That didn't work", description: 'Go back and try again.' })
		);
	}

	/** The error's own message, when it says more than the status does. */
	export function errorDetail(message: string | undefined): string | null {
		const text = message?.trim();
		return text && !GENERIC.has(text) ? text : null;
	}
</script>

<script lang="ts">
	import {
		CircleAlert,
		CloudOff,
		LockKeyhole,
		LogIn,
		SearchX,
		ServerCrash,
		Timer
	} from '@lucide/svelte';
	import type { Snippet } from 'svelte';
	import Button from './Button.svelte';

	type Props = {
		status: number;
		/** The error's message (shown when it's more specific than the status). */
		message?: string;
		/** For unexpected errors: what to quote to support. */
		reference?: string;
		/** Where "Home" goes. */
		home?: string;
		/** Where to sign in, for a 401; the current page is added as `next`. */
		signIn?: string;
		/** `page` fills the window (no app around it); `inline` sits in the app's content area. */
		variant?: 'page' | 'inline';
		/** Shown above the status in the `page` variant, e.g. a logo. */
		brand?: Snippet;
		/** The browser tab's title after the error's, e.g. "Huxley". */
		siteName?: string;
	};

	let {
		status,
		message,
		reference,
		home = '/',
		signIn,
		variant = 'page',
		brand,
		siteName
	}: Props = $props();

	let copy = $derived(errorCopy(status));
	let detail = $derived(errorDetail(message));
	let Icon = $derived(
		status === 401
			? LogIn
			: status === 403
				? LockKeyhole
				: status === 404
					? SearchX
					: status === 408 || status === 504
						? Timer
						: status === 502 || status === 503
							? CloudOff
							: status >= 500
								? ServerCrash
								: CircleAlert
	);

	function signInHref(): string {
		const next = `${location.pathname}${location.search}`;
		return `${signIn}?next=${encodeURIComponent(next)}`;
	}
</script>

<svelte:head>
	<title>{copy.title}{siteName ? ` · ${siteName}` : ''}</title>
</svelte:head>

{#snippet body()}
	<div class="flex flex-col items-center text-center">
		<div class="mb-4 rounded-full bg-accent-soft p-3 text-accent" aria-hidden="true">
			<Icon size={28} />
		</div>
		<p class="font-mono text-sm text-fg-subtle">Error {status}</p>
		<h1 class="mt-1 text-xl font-semibold text-fg">{copy.title}</h1>
		<p class="mt-2 max-w-md text-sm text-fg-muted">{copy.description}</p>
		{#if detail}
			<p class="mt-3 max-w-md rounded-control bg-surface-sunken px-3 py-2 text-sm text-fg">
				{detail}
			</p>
		{/if}
		<div class="mt-6 flex flex-wrap justify-center gap-2">
			{#if status === 401 && signIn}
				<Button variant="primary" onclick={() => (location.href = signInHref())}>Sign In</Button>
				<Button href={home}>Home</Button>
			{:else if status >= 500 || status === 408 || status === 429}
				<Button variant="primary" onclick={() => location.reload()}>Try Again</Button>
				<Button href={home}>Home</Button>
			{:else}
				<Button variant="primary" href={home}>Home</Button>
				<Button onclick={() => history.back()}>Go Back</Button>
			{/if}
		</div>
		{#if reference}
			<p class="mt-6 text-xs text-fg-subtle">
				Reference: <code class="font-mono select-all">{reference}</code>
			</p>
		{/if}
	</div>
{/snippet}

{#if variant === 'page'}
	<main class="flex min-h-screen items-center justify-center bg-bg px-4 py-10">
		<div class="w-full max-w-lg">
			{#if brand}<div class="mb-6 flex justify-center">{@render brand()}</div>{/if}
			<div class="rounded-card border border-border bg-surface px-6 py-10 shadow-card">
				{@render body()}
			</div>
		</div>
	</main>
{:else}
	<div class="flex justify-center px-4 py-16">{@render body()}</div>
{/if}
