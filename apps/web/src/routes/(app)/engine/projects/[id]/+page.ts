import type { components } from '@usehuxley/api-client';
import type { PageLoad } from './$types';

export type KnowledgePage = components['schemas']['EngineProjectPage'];

/**
 * The open tab (`?tab=`) and, on Knowledge, the open page (`?page=`, else
 * the first) with its body. Apart from the server's load, so moving between
 * pages doesn't reload the project's items.
 */
export const load: PageLoad = async ({ data, url, params, fetch }) => {
	const tab = url.searchParams.get('tab') === 'knowledge' ? 'knowledge' : 'overview';
	let knowledgePage: KnowledgePage | null = null;
	let missing: string | null = null;
	if (tab === 'knowledge' && data.pages.length) {
		const wanted = url.searchParams.get('page');
		const slug = data.pages.some((p) => p.slug === wanted) ? wanted! : data.pages[0].slug;
		if (wanted && wanted !== slug) missing = wanted;
		const res = await fetch(
			`/engine/projects/${encodeURIComponent(params.id)}/knowledge/${encodeURIComponent(slug)}`
		);
		if (res.ok) knowledgePage = (await res.json()) as KnowledgePage;
	}
	return { ...data, tab, knowledgePage, missingPage: missing };
};
