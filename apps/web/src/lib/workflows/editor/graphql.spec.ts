import { describe, expect, it } from 'vitest';
import {
	graphqlOutputNames,
	graphqlOutputsFor,
	graphqlSchemaKey,
	parseSelection,
	type GraphqlTypes
} from './graphql.ts';
import { namesFor } from './suggest.ts';

const schema: GraphqlTypes = {
	queryType: 'Query',
	mutationType: 'Mutation',
	types: {
		Query: { ticket: 'Ticket', tickets: 'TicketConnection!' },
		Mutation: { closeTicket: 'Ticket' },
		Ticket: { id: 'ID!', subject: 'String', owner: 'User', tags: '[String!]!' },
		User: { name: 'String!' },
		TicketConnection: { nodes: '[Ticket]', pageInfo: 'PageInfo!' },
		PageInfo: { endCursor: 'String', hasNextPage: 'Boolean!' }
	}
};

describe('a GraphQL query’s selection', () => {
	it('reads fields, aliases, arguments, directives and fragments', () => {
		const selection = parseSelection(`
			# a comment { not: a field }
			query Ticket($id: ID!, $with: Boolean = false) {
				ticket(id: $id, note: "a } in a string") {
					id
					title: subject
					owner @include(if: $with) { ...Who }
					... on Ticket { tags }
				}
			}
			fragment Who on User { name }
		`);
		expect(selection?.operation).toBe('query');
		expect(selection?.fields).toEqual([
			{
				key: 'ticket',
				field: 'ticket',
				children: [
					{ key: 'id', field: 'id', children: [] },
					{ key: 'title', field: 'subject', children: [] },
					{
						key: 'owner',
						field: 'owner',
						children: [{ key: 'name', field: 'name', children: [] }]
					},
					{ key: 'tags', field: 'tags', children: [] }
				]
			}
		]);
		expect(parseSelection('{ a b { c } }')?.fields.map((f) => f.key)).toEqual(['a', 'b']);
		// The operation named, when there are several.
		const two = 'query A { a } mutation B($x: Int) { b(x: $x) { id } }';
		expect(parseSelection(two, 'B')?.operation).toBe('mutation');
		expect(parseSelection(two)?.fields[0].key).toBe('a');
		expect(parseSelection('not graphql at all')).toBeNull();
		// A fragment that spreads itself doesn't loop for ever.
		expect(parseSelection('{ a { ...F } } fragment F on A { b { ...F } }')).not.toBeNull();
	});
});

describe('GraphQL output names', () => {
	const step = (query: string, extra: Record<string, unknown> = {}) => ({
		type: 'graphql.request',
		api: 'helpdesk',
		with: { query },
		...extra
	});

	it('are each event’s, for a subscription', () => {
		const names = graphqlOutputNames(
			'watch',
			{
				type: 'graphql.request',
				api: 'helpdesk',
				with: {
					query: 'subscription { ticketCreated { id } }',
					subscription: { events: 2 }
				}
			},
			{
				...schema,
				subscriptionType: 'Subscription',
				types: { ...schema.types, Subscription: { ticketCreated: 'Ticket!' } }
			}
		).map((n) => n.label);
		expect(names).toContain('steps.watch.output.events');
		expect(names).toContain('steps.watch.output.ended');
		expect(names).toContain('steps.watch.output.events[0].ticketCreated.id');
		expect(names).not.toContain('steps.watch.output.data');
	});

	it('follow the query, with types from the schema, stopping at lists', () => {
		const names = graphqlOutputNames(
			'get',
			step('query($id: ID!) { ticket(id: $id) { id title: subject owner { name } tags } }'),
			schema
		);
		const byLabel = Object.fromEntries(names.map((n) => [n.label, n.detail]));
		expect(byLabel['steps.get.output.data']).toBeDefined();
		expect(byLabel).toMatchObject({
			'steps.get.output.data.ticket': 'Ticket',
			'steps.get.output.data.ticket.id': 'ID!',
			'steps.get.output.data.ticket.title': 'String',
			'steps.get.output.data.ticket.owner.name': 'String!',
			'steps.get.output.data.ticket.tags': '[String!]!'
		});
		const lists = graphqlOutputNames(
			'all',
			step('{ tickets { nodes { id } pageInfo { hasNextPage } } }'),
			schema
		).map((n) => n.label);
		expect(lists).toContain('steps.all.output.data.tickets.nodes');
		expect(lists).not.toContain('steps.all.output.data.tickets.nodes.id');
		expect(lists).toContain('steps.all.output.data.tickets.pageInfo.hasNextPage');
		// A mutation reads the mutation type.
		const closed = graphqlOutputNames('c', step('mutation { closeTicket(id: 1) { id } }'), schema);
		expect(closed.find((n) => n.label === 'steps.c.output.data.closeTicket.id')?.detail).toBe(
			'ID!'
		);
	});

	it('without the schema, offer only the top-level fields', () => {
		const labels = graphqlOutputNames('get', step('{ ticket(id: 1) { id } }')).map((n) => n.label);
		expect(labels).toContain('steps.get.output.data.ticket');
		expect(labels).not.toContain('steps.get.output.data.ticket.id');
	});

	it('a paged step gives its items', () => {
		const labels = graphqlOutputNames(
			'all',
			step('{ tickets { nodes { id } } }', { paginate: { style: 'relay' } }),
			schema
		).map((n) => n.label);
		expect(labels).toEqual([
			'steps.all.output.items',
			'steps.all.output.pages',
			'steps.all.output.truncated'
		]);
	});

	it('use only the schema kept for the same organization and connection', () => {
		const doc = {
			apiVersion: 'usehuxley.io/v1',
			kind: 'Workflow',
			metadata: { key: 'k', name: 'n' },
			spec: {
				steps: [
					{ id: 'get', ...step('{ ticket(id: 1) { id } }') },
					{ id: 'log', type: 'log', message: 'x' }
				]
			}
		};
		const kept = { [graphqlSchemaKey('org-a', 'helpdesk', undefined)]: schema };
		const deep = 'steps.get.output.data.ticket.id';
		const names = (orgId: string) =>
			namesFor(doc, ['spec', 'steps', 1], graphqlOutputsFor(orgId, kept)).map((n) => n.label);
		expect(names('org-a')).toContain(deep);
		// Another organization's editor doesn't see org-a's schema.
		expect(names('org-b')).not.toContain(deep);
		expect(names('org-b')).toContain('steps.get.output.data.ticket');
		// Nor does another connection.
		const other = namesFor(
			{
				...doc,
				spec: { steps: [{ ...doc.spec.steps[0], connection: 'acme' }, doc.spec.steps[1]] }
			},
			['spec', 'steps', 1],
			graphqlOutputsFor('org-a', kept)
		).map((n) => n.label);
		expect(other).not.toContain(deep);
	});
});
