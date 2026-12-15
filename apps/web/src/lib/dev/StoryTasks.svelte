<script lang="ts">
	import { enhance } from '$app/forms';
	import { Button, Input } from '@usehuxley/ui';
	import { Plus, X } from '@lucide/svelte';
	import { done } from './submit.ts';

	type Props = {
		tasks: { id: string; text: string; done: boolean }[];
		canWrite: boolean;
	};
	let { tasks, canWrite }: Props = $props();
	let finished = $derived(tasks.filter((t) => t.done).length);
</script>

<section class="flex flex-col gap-2" aria-label="Tasks">
	<h2 class="text-sm font-semibold text-fg">
		Tasks {#if tasks.length}<span class="font-normal text-fg-muted">
				{finished}/{tasks.length}
			</span>{/if}
	</h2>
	{#if tasks.length}
		<ul class="flex flex-col gap-1">
			{#each tasks as task (task.id)}
				<li class="group flex items-center gap-2">
					<form
						method="POST"
						action="?/saveTask"
						use:enhance={done(null)}
						class="flex flex-1 gap-2"
					>
						<input type="hidden" name="id" value={task.id} />
						<input type="hidden" name="text" value={task.text} />
						<input type="hidden" name="done" value={String(!task.done)} />
						<input
							type="checkbox"
							checked={task.done}
							disabled={!canWrite}
							aria-label={task.text}
							onchange={(e: Event) => (e.currentTarget as HTMLInputElement).form?.requestSubmit()}
						/>
						<span class="text-sm {task.done ? 'text-fg-muted line-through' : 'text-fg'}">
							{task.text}
						</span>
					</form>
					{#if canWrite}
						<form method="POST" action="?/deleteTask" use:enhance={done(null)}>
							<input type="hidden" name="id" value={task.id} />
							<button
								class="grid size-6 place-items-center rounded text-fg-subtle opacity-0 group-hover:opacity-100 hover:text-danger focus:opacity-100"
								aria-label="Delete task {task.text}"
							>
								<X size={13} />
							</button>
						</form>
					{/if}
				</li>
			{/each}
		</ul>
	{/if}
	{#if canWrite}
		<form method="POST" action="?/addTask" data-reset use:enhance={done(null)} class="flex gap-2">
			<div class="flex-1">
				<Input
					name="text"
					aria-label="New task"
					placeholder="Add a task"
					maxlength={500}
					required
				/>
			</div>
			<Button type="submit" size="sm" aria-label="Add Task"><Plus size={15} /></Button>
		</form>
	{/if}
</section>
