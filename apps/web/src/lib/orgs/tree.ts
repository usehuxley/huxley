// The organization tree on Settings → Organizations: the API's flat list
// (ordered by path) as a tree, and the rows to show for what is expanded
// and searched. Pure, so it is unit-tested and cheap for hundreds of orgs.

export type TreeOrg = {
	id: string;
	name: string;
	parentId?: string | null;
	status: string;
};

export type OrgNode<T extends TreeOrg> = {
	org: T;
	parent: OrgNode<T> | null;
	children: OrgNode<T>[];
	/** 1 for a root. */
	level: number;
	/** All sub-organizations below it, at any depth. */
	descendants: number;
};

export type TreeRow<T extends TreeOrg> = {
	node: OrgNode<T>;
	/** Shown with its children (a parent that is expanded, or opened by a search). */
	expanded: boolean;
	/** Whether it has children to show (any, or on a path to a match while searching). */
	hasChildren: boolean;
	/**
	 * For each ancestor between the root and its parent (levels 2 to its own
	 * minus 1): whether that ancestor has siblings still to come, so a guide
	 * line runs down past this row. A root's children have none.
	 */
	guides: boolean[];
	/** The last of its siblings shown (its elbow ends here). */
	last: boolean;
	/** Its position among the siblings shown, from 1, and how many there are. */
	posinset: number;
	setsize: number;
	/** The name matches the search. */
	match: boolean;
};

const byName = new Intl.Collator(undefined, { sensitivity: 'base', numeric: true });

/**
 * Builds the tree. Siblings sort by name. An org whose parent isn't in the
 * list (the caller can't see it) is a root. `includeArchived` false leaves
 * archived orgs and everything under them out.
 */
export function buildTree<T extends TreeOrg>(orgs: T[], includeArchived = true): OrgNode<T>[] {
	const kept = includeArchived ? orgs : orgs.filter((o) => o.status !== 'archived');
	const nodes = new Map<string, OrgNode<T>>();
	for (const org of kept) {
		nodes.set(org.id, { org, parent: null, children: [], level: 1, descendants: 0 });
	}
	const known = new Set(orgs.map((o) => o.id));
	const roots: OrgNode<T>[] = [];
	for (const node of nodes.values()) {
		const parent = node.org.parentId ? nodes.get(node.org.parentId) : undefined;
		if (parent) {
			node.parent = parent;
			parent.children.push(node);
		} else if (!node.org.parentId || !known.has(node.org.parentId)) {
			// A root, or under an org the caller can't see. (Under an archived
			// org that is hidden, it is hidden too.)
			roots.push(node);
		}
	}
	const finish = (list: OrgNode<T>[], level: number): number => {
		list.sort((a, b) => byName.compare(a.org.name, b.org.name));
		let total = 0;
		for (const node of list) {
			node.level = level;
			node.descendants = finish(node.children, level + 1);
			total += 1 + node.descendants;
		}
		return total;
	};
	finish(roots, 1);
	return roots;
}

/** Every node, depth first. */
export function* walk<T extends TreeOrg>(nodes: OrgNode<T>[]): Generator<OrgNode<T>> {
	for (const node of nodes) {
		yield node;
		yield* walk(node.children);
	}
}

/** Lower-cased search words; a name matches when it has all of them. */
export function searchTerms(query: string): string[] {
	return query.toLowerCase().split(/\s+/).filter(Boolean);
}

export function matches(name: string, terms: string[]): boolean {
	if (!terms.length) return false;
	const lower = name.toLowerCase();
	return terms.every((t) => lower.includes(t));
}

/** `name` split into plain and matching parts, to highlight the matches. */
export function highlight(name: string, terms: string[]): { text: string; hit: boolean }[] {
	if (!terms.length) return [{ text: name, hit: false }];
	const lower = name.toLowerCase();
	const hit = new Array<boolean>(name.length).fill(false);
	for (const term of terms) {
		for (let at = lower.indexOf(term); at !== -1; at = lower.indexOf(term, at + 1)) {
			hit.fill(true, at, at + term.length);
		}
	}
	const parts: { text: string; hit: boolean }[] = [];
	for (let i = 0; i < name.length; i++) {
		const last = parts.at(-1);
		if (last && last.hit === hit[i]) last.text += name[i];
		else parts.push({ text: name[i], hit: hit[i] });
	}
	return parts;
}

/**
 * The rows to show. Without a search: each root, and the children of every
 * expanded node. With one, it is a filter: only the nodes whose names match
 * and their ancestors, each ancestor opened to show its matches (expanded
 * state doesn't apply until the search is cleared).
 */
export function visibleRows<T extends TreeOrg>(
	roots: OrgNode<T>[],
	isExpanded: (id: string) => boolean,
	query = ''
): TreeRow<T>[] {
	const terms = searchTerms(query);
	const searching = terms.length > 0;
	// While searching: the nodes on a path to a match.
	const keep = new Set<string>();
	const matched = new Set<string>();
	if (searching) {
		const mark = (node: OrgNode<T>): boolean => {
			let any = matches(node.org.name, terms);
			if (any) matched.add(node.org.id);
			for (const child of node.children) if (mark(child)) any = true;
			if (any) keep.add(node.org.id);
			return any;
		};
		for (const root of roots) mark(root);
	}
	const shownOf = (list: OrgNode<T>[]) =>
		searching ? list.filter((n) => keep.has(n.org.id)) : list;

	const rows: TreeRow<T>[] = [];
	const add = (list: OrgNode<T>[], guides: boolean[]) => {
		const shown = shownOf(list);
		shown.forEach((node, i) => {
			const last = i === shown.length - 1;
			const children = shownOf(node.children);
			const hasChildren = children.length > 0;
			const expanded = hasChildren && (searching || isExpanded(node.org.id));
			rows.push({
				node,
				expanded,
				hasChildren,
				guides,
				last,
				posinset: i + 1,
				setsize: shown.length,
				match: matched.has(node.org.id)
			});
			// A root's children hang off it with no guide of their own above.
			if (expanded) add(node.children, node.level === 1 ? [] : [...guides, !last]);
		});
	};
	add(roots, []);
	return rows;
}
