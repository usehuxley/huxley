// Types for the Workbench shell (components/Workbench.svelte).

import type { Component } from 'svelte';

type Icon = Component<{ size?: number | string; class?: string }>;

export type SpaceMenuItem = {
	href: string;
	label: string;
	/** A count shown at the end, e.g. open tickets in a queue. */
	count?: number | null;
	/** Shows the count as urgent. */
	hot?: boolean;
	/** Other path prefixes it's lit on, e.g. the pages its list opens. */
	paths?: string[];
};

export type SpaceMenuGroup = { label?: string; items: SpaceMenuItem[] };

/** A top-level area of the app: one button on the rail and its own menu. */
export type Space = {
	id: string;
	label: string;
	icon: Icon;
	/** Where the rail button goes. */
	href: string;
	/** Path prefixes that belong to this space, e.g. `/tickets`. `/` matches only the root. */
	paths: string[];
	badge?: number | null;
	menu?: SpaceMenuGroup[];
	/**
	 * False when the app draws the space's rail button itself, e.g. Settings
	 * at the bottom of the rail (`railEnd`). Its menu still opens on its
	 * pages.
	 */
	railButton?: boolean;
};
