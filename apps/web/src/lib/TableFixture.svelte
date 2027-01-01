<!-- For tableRows.svelte.spec.ts: a small table with a link and a button in each row. -->
<script lang="ts">
	import { Table, TableView, Th } from '@usehuxley/ui';
	let { opened }: { opened: (name: string) => void } = $props();
	const view = new TableView(() => [{ name: 'Beta' }, { name: 'Alpha' }], { name: (r) => r.name });
</script>

<Table {view} noun="things" aria-label="Things">
	<thead><tr><Th sort="name">Name</Th><Th>Kind</Th><Th>Actions</Th></tr></thead>
	<tbody>
		{#each view.shown as r (r.name)}
			<tr>
				<td>
					<button type="button" data-row-link onclick={() => opened(r.name)}>{r.name}</button>
				</td>
				<td>Thing</td>
				<td><button type="button">Other {r.name}</button></td>
			</tr>
		{/each}
	</tbody>
</Table>
