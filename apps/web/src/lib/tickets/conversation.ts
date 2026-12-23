// The ticket page's conversation (sc-265, sc-266): who a message is from,
// the order it's read in and what's shown. The order is kept per person on
// the server (the `ticket.conversation` UI preference), for every ticket.

/** The preference key the conversation's settings are kept under. */
export const CONVERSATION_KEY = 'ticket.conversation';

export type Order = 'oldest' | 'newest';
// 'activity': what was done to the ticket (status, assignments, links…).
export type Show = 'all' | 'messages' | 'activity';

export const ORDERS: readonly { value: Order; label: string }[] = [
	{ value: 'oldest', label: 'Oldest First' },
	{ value: 'newest', label: 'Newest First' }
];
export const SHOWS: readonly { value: Show; label: string }[] = [
	{ value: 'all', label: 'All' },
	{ value: 'messages', label: 'Messages' },
	{ value: 'activity', label: 'Activity' }
];

export interface ConversationPrefs {
	order: Order;
}

/** A saved preference made whole: oldest first unless it says newest. */
export function normalizePrefs(value: unknown): ConversationPrefs {
	const order = typeof value === 'object' && value !== null && (value as { order?: unknown }).order;
	return { order: order === 'newest' ? 'newest' : 'oldest' };
}

/**
 * Who a note speaks for: the client (a contact, by the portal or email),
 * a technician (staff, in public), or staff among themselves (an internal
 * note); resolutions are their own.
 */
export type Voice = 'client' | 'technician' | 'internal' | 'resolution';

export function voiceOf(note: { kind: string; authorUserId?: string | null }): Voice {
	if (note.kind === 'internal') return 'internal';
	if (note.kind === 'resolution') return 'resolution';
	return note.authorUserId ? 'technician' : 'client';
}

/** Entries by time, in `order`, keeping only what `show` asks for. */
export function arrange<T extends { at: string; message: boolean }>(
	entries: readonly T[],
	order: Order,
	show: Show = 'all'
): T[] {
	const kept = entries.filter((e) =>
		show === 'all' ? true : show === 'messages' ? e.message : !e.message
	);
	const sorted = kept.sort((a, b) => a.at.localeCompare(b.at));
	return order === 'newest' ? sorted.reverse() : sorted;
}
