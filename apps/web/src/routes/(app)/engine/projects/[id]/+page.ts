import type { components } from '@usehuxley/api-client';
import type { ProjectAssistant } from '#lib/assistant/live.ts';
import type { PageLoad } from './$types';

export type KnowledgePage = components['schemas']['EngineProjectPage'];

const TABS = ['overview', 'knowledge', 'assistant'] as const;
export type ProjectTab = (typeof TABS)[number];

/**
 * The open tab (`?tab=`); on Knowledge, the open page (`?page=`, else the
 * first) with its body; on Assistant, the project's conversations and the
 * open one (`?conversation=`). Apart from the server's load, so moving
 * between pages or conversations doesn't reload the project's items.
 */
export const load: PageLoad = async ({ data, url, params, fetch, depends }) => {
	const wantedTab = url.searchParams.get('tab');
	const tab: ProjectTab = TABS.find((t) => t === wantedTab) ?? 'overview';
	const base = `/engine/projects/${encodeURIComponent(params.id)}`;
	let knowledgePage: KnowledgePage | null = null;
	let missing: string | null = null;
	if (tab === 'knowledge' && data.pages.length) {
		const wanted = url.searchParams.get('page');
		const slug = data.pages.some((p) => p.slug === wanted) ? wanted! : data.pages[0].slug;
		if (wanted && wanted !== slug) missing = wanted;
		const res = await fetch(`${base}/knowledge/${encodeURIComponent(slug)}`);
		if (res.ok) knowledgePage = (await res.json()) as KnowledgePage;
	}
	let assistant: ProjectAssistant | null = null;
	if (tab === 'assistant') {
		depends('engine-project:assistant');
		const query = new URLSearchParams({ org: data.project.orgId });
		const open = url.searchParams.get('conversation');
		if (open) query.set('conversation', open);
		const res = await fetch(`${base}/assistant?${query}`);
		if (res.ok) assistant = (await res.json()) as ProjectAssistant;
	}
	return { ...data, tab, knowledgePage, missingPage: missing, assistant };
};
