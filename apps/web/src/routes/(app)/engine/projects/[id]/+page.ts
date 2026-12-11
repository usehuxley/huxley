import type { components } from '@usehuxley/api-client';
import type { PageLoad } from './$types';

export type KnowledgePage = components['schemas']['EngineProjectPage'];
export type PackPlan = components['schemas']['PackPlan'];
type Packing = { plan: PackPlan; orgName: string | null };

const TABS = ['overview', 'knowledge', 'pack'] as const;
type Tab = (typeof TABS)[number];

/**
 * The open tab (`?tab=`) and, on Knowledge, the open page (`?page=`, else
 * the first) with its body; on Pack, what a pack of the project would hold.
 * Apart from the server's load, so moving between pages doesn't reload the
 * project's items.
 */
export const load: PageLoad = async ({ data, url, params, fetch }) => {
	const asked = url.searchParams.get('tab');
	const tab: Tab = TABS.find((t) => t === asked) ?? 'overview';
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
	const packPlan: Packing | null =
		tab === 'pack'
			? await fetch(
					`/engine/projects/${encodeURIComponent(params.id)}/pack-plan?orgId=${encodeURIComponent(data.project.orgId)}`
				).then((res) => (res.ok ? (res.json() as Promise<Packing>) : null))
			: null;
	return { ...data, tab, knowledgePage, missingPage: missing, packPlan };
};
