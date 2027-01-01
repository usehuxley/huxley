<script lang="ts">
	import PageTitle from '#lib/PageTitle.svelte';
	import { enhance } from '#lib/enhance.ts';
	import { resolve } from '$app/paths';
	import { Download } from '@lucide/svelte';
	import {
		Badge,
		Button,
		Card,
		Dialog,
		EmptyState,
		Field,
		Input,
		Select,
		Tabs,
		Table,
		Th,
		TableView
	} from '@usehuxley/ui';
	import { toasted } from '#lib/compliance/enhance.ts';
	import {
		IMPL_STATUSES,
		REQUIREMENT_STATUSES,
		RESPONSIBILITIES,
		implTone,
		label,
		requirementTone
	} from '#lib/compliance/labels.ts';
	import type { PageProps } from './$types';

	let { data, form }: PageProps = $props();
	let p = $derived(data.program);
	const initialTab = () => data.tab;
	let tab = $state(initialTab());

	// Adding a framework.
	let addVersion = $state('');
	let adding = $derived(data.addable.find((v) => v.id === addVersion));

	// Applicability of one requirement.
	type Req = (typeof data.requirements)[number];
	let deciding = $state<Req | null>(null);
	let decideOpen = $state(false);
	let choice = $state('yes');
	function decide(r: Req) {
		deciding = r;
		choice = r.applicable ? 'no' : 'yes';
		decideOpen = true;
	}

	// A control's implementation.
	type Ctl = (typeof data.controls)[number];
	let editing = $state<Ctl | null>(null);
	let editOpen = $state(false);
	let responsibility = $state('msp');
	function edit(c: Ctl) {
		editing = c;
		responsibility = c.responsibility;
		editOpen = true;
	}

	// Findings: a new one (null id) or one being changed.
	type FindingRow = (typeof data.findings)[number];
	let findingOpen = $state(false);
	let finding = $state<FindingRow | null>(null);
	let milestones = $state<{ title: string; dueOn: string; done: boolean }[]>([]);
	function editFinding(f: FindingRow | null) {
		finding = f;
		milestones = (f?.milestones ?? []).map((m) => ({
			title: m.title,
			dueOn: m.dueOn ?? '',
			done: m.done ?? false
		}));
		findingOpen = true;
	}
	let starting = $state(false);
	const SEVERITY_TONE: Record<string, 'neutral' | 'warning' | 'danger'> = {
		low: 'neutral',
		moderate: 'warning',
		high: 'danger',
		critical: 'danger'
	};
	const KINDS = [
		{ value: 'self', label: 'Self-assessment' },
		{ value: 'internal_audit', label: 'Internal audit' },
		{ value: 'readiness', label: 'Readiness review' },
		{ value: 'external_audit', label: 'External audit' }
	];
	const FINDING_STATUSES = [
		{ value: 'open', label: 'Open' },
		{ value: 'in_progress', label: 'In Progress' },
		{ value: 'resolved', label: 'Resolved' },
		{ value: 'risk_accepted', label: 'Covered by an accepted risk' }
	];

	let shared = $derived(data.controls.filter((c) => c.responsibility !== 'msp').length);

	const controlView = new TableView(() => data.controls, {
		control: (c) => c.ref,
		requirements: (c) => c.requirementCount,
		status: (c) => label(IMPL_STATUSES, c.status),
		responsibility: (c) => label(RESPONSIBILITIES, c.responsibility),
		evidence: (c) => c.evidenceCount,
		owner: (c) => c.ownerName,
		target: (c) => c.targetDate
	});
</script>

<PageTitle title={`${p.name} · Compliance`} />

<div class="flex flex-col gap-5">
	<div>
		<a href={resolve('/(app)/compliance/programs')} class="text-sm text-fg-muted hover:text-fg">
			Compliance Programs
		</a>
		<h1 class="text-[26px] leading-tight font-extrabold tracking-tight text-fg">{p.name}</h1>
		<p class="mt-1 text-sm text-fg-subtle">
			{p.orgName}{#if p.ownerName}
				· owned by {p.ownerName}{/if}
			{#if p.status === 'archived'}<Badge>Archived</Badge>{/if}
		</p>
	</div>

	<Tabs
		bind:value={tab}
		label="Program sections"
		items={[
			{ value: 'overview', label: 'Overview' },
			{ value: 'requirements', label: 'Requirements' },
			{ value: 'controls', label: `Controls (${data.controls.length})` },
			{
				value: 'requests',
				label: `Requests (${data.requests.filter((r) => r.status === 'submitted' || r.status === 'open').length})`
			},
			{ value: 'assessments', label: `Assessments (${data.assessments.length})` },
			{ value: 'findings', label: `Findings (${data.findings.length})` },
			{ value: 'details', label: 'Details' }
		]}
	>
		{#snippet panel(value)}
			{#if value === 'overview'}
				{#if p.frameworks.length === 0}
					<EmptyState
						title="No frameworks yet"
						description="Add the frameworks this program follows."
					/>
				{/if}
				<div class="grid gap-4 lg:grid-cols-2">
					{#each p.frameworks as f (f.versionId)}
						<Card
							title="{f.frameworkName} {f.version}"
							description={f.profileName ?? 'Every requirement'}
						>
							{#snippet actions()}
								<!-- eslint-disable svelte/no-navigation-without-resolve -->
								<a
									href="/compliance/programs/{p.id}/soa?versionId={f.versionId}"
									class="inline-flex items-center gap-1 text-sm text-fg-muted hover:text-fg"
									download
								>
									<Download size={14} /> Statement of Applicability
								</a>
								<!-- eslint-enable svelte/no-navigation-without-resolve -->
							{/snippet}
							<div class="flex items-end gap-4">
								<p class="text-4xl font-extrabold text-fg" aria-label="Score">{f.posture.score}%</p>
								<dl class="grid grid-cols-3 gap-x-4 gap-y-1 text-sm">
									<dt class="text-fg-muted">Met</dt>
									<dd class="col-span-2 font-medium text-fg">{f.posture.met}</dd>
									<dt class="text-fg-muted">Partly met</dt>
									<dd class="col-span-2 font-medium text-fg">{f.posture.partial}</dd>
									<dt class="text-fg-muted">Not met</dt>
									<dd class="col-span-2 font-medium text-fg">{f.posture.notMet}</dd>
									<dt class="text-fg-muted">Gaps</dt>
									<dd class="col-span-2 font-medium text-fg">{f.posture.gap}</dd>
								</dl>
							</div>
							<p class="mt-2 text-xs text-fg-subtle">
								Of {f.posture.applicable} requirements that apply ({f.posture.notApplicable} don't).
								{#if !f.current}This is an older version of the framework.{/if}
							</p>
							{#if data.canAssess}
								<form method="POST" action="?/removeFramework" class="mt-3" use:enhance={toasted()}>
									<input type="hidden" name="versionId" value={f.versionId} />
									<Button size="sm" variant="ghost" type="submit">Remove From the Program</Button>
								</form>
							{/if}
						</Card>
					{/each}
				</div>
				{#if data.canAssess && data.addable.length > 0}
					<Card title="Add a Framework">
						<form
							method="POST"
							action="?/setFramework"
							class="flex flex-wrap items-end gap-2"
							use:enhance={toasted()}
						>
							<Field label="Framework" for="add-version">
								<Select
									id="add-version"
									name="versionId"
									bind:value={addVersion}
									options={[
										{ value: '', label: 'Choose one' },
										...data.addable.map((v) => ({ value: v.id, label: v.label }))
									]}
								/>
							</Field>
							{#if adding && adding.profiles.length > 0}
								<Field label="Profile" for="add-profile">
									<Select
										id="add-profile"
										name="profileId"
										options={[
											{ value: '', label: 'Every requirement' },
											...adding.profiles.map((x) => ({ value: x.id, label: x.name }))
										]}
									/>
								</Field>
							{/if}
							<Button type="submit" disabled={!addVersion}>Add</Button>
						</form>
					</Card>
				{/if}
			{:else if value === 'requirements'}
				{#if p.frameworks.length === 0}
					<EmptyState title="No frameworks yet" description="Add one on the Overview." />
				{:else}
					<form method="GET" class="mb-4 flex flex-wrap items-center gap-2">
						<input type="hidden" name="tab" value="requirements" />
						<label for="framework" class="sr-only">Framework</label>
						<Select
							id="framework"
							name="framework"
							value={data.versionId}
							options={p.frameworks.map((f) => ({
								value: f.versionId,
								label: `${f.frameworkName} ${f.version}`
							}))}
						/>
						<label for="status" class="sr-only">Status</label>
						<Select
							id="status"
							name="status"
							value={data.filters.status}
							options={[{ value: '', label: 'Any status' }, ...REQUIREMENT_STATUSES]}
						/>
						<label for="q" class="sr-only">Search</label>
						<Input id="q" name="q" value={data.filters.q} placeholder="Search requirements" />
						<Button type="submit">Show</Button>
					</form>
					<Card>
						<ol class="divide-y divide-border" aria-label="Program requirements">
							{#each data.requirements as r (r.id)}
								<li
									class="flex flex-wrap items-start gap-3 py-2.5"
									style="padding-left: {Math.min(r.depth, 6) * 1.25}rem"
								>
									<div class="min-w-0 flex-1">
										{#if r.assessable}
											<span class="font-mono text-sm font-semibold text-fg">{r.ref}</span>
											{#if r.title}<span class="ml-1 text-sm text-fg">{r.title}</span>{/if}
											{#if r.statement}<p class="line-clamp-2 text-sm text-fg-muted">
													{r.statement}
												</p>{/if}
											{#if !r.applicable && r.justification}
												<p class="mt-0.5 text-xs text-fg-subtle">
													Doesn't apply: {r.justification}
												</p>
											{/if}
											{#if r.controls.length > 0}
												<div class="mt-1 flex flex-wrap gap-1.5">
													{#each r.controls as c (c.id)}
														<Badge tone={implTone(c.status)}>
															{c.ref} · {label(IMPL_STATUSES, c.status)}
														</Badge>
													{/each}
												</div>
											{/if}
										{:else}
											<p class="font-semibold text-fg">
												<span class="font-mono text-sm">{r.ref}</span>
												{r.title ?? ''}
											</p>
										{/if}
									</div>
									{#if r.assessable && r.status}
										<div class="flex items-center gap-2">
											<Badge tone={requirementTone(r.status)}>
												{label(REQUIREMENT_STATUSES, r.status)}
											</Badge>
											{#if data.canAssess}
												<Button
													size="sm"
													variant="ghost"
													onclick={() => decide(r)}
													aria-label="Applicability of {r.ref}"
												>
													{r.applicable ? 'Applies' : "Doesn't Apply"}
												</Button>
											{/if}
										</div>
									{/if}
								</li>
							{:else}
								<li class="py-3 text-sm text-fg-muted">Nothing matches.</li>
							{/each}
						</ol>
					</Card>
				{/if}
			{:else if value === 'controls'}
				<p class="mb-3 text-sm text-fg-muted">
					The controls behind this program's requirements, and who's responsible for each: the
					shared responsibility matrix. {shared} of {data.controls.length} are the client's, shared or
					a third party's.
				</p>
				{#if data.signoff && data.controls.length > 0}
					<div
						class="mb-3 flex flex-wrap items-center gap-3 rounded-lg border border-border bg-surface px-4 py-3 text-sm"
						aria-label="Client sign-off"
						role="status"
					>
						{#if data.signoff.last}
							<span class="text-fg">
								Signed off by {data.signoff.last.signerName} on
								{new Date(data.signoff.last.signedAt).toLocaleDateString()}.
							</span>
							{#if !data.signoff.last.current}
								<Badge tone="warning">Responsibilities changed since</Badge>
							{/if}
						{:else}
							<span class="text-fg-muted">The client hasn't signed off this matrix.</span>
						{/if}
						{#if data.signoff.requestedAt}
							<Badge tone="info">
								Asked {new Date(data.signoff.requestedAt).toLocaleDateString()}
							</Badge>
						{/if}
						{#if data.canAssess}
							<form method="POST" action="?/requestSignoff" class="ml-auto" use:enhance={toasted()}>
								<Button size="sm" type="submit">Ask the Client to Sign Off</Button>
							</form>
						{/if}
					</div>
				{/if}
				{#if data.controls.length === 0}
					<EmptyState
						title="No controls in scope"
						description="Map controls to this program's framework requirements first."
					/>
				{:else}
					<Card>
						<Table
							view={controlView}
							noun="controls"
							card={false}
							aria-label="Responsibility matrix"
						>
							<thead>
								<tr>
									<Th sort="control">Control</Th>
									<Th sort="requirements">Requirements</Th>
									<Th sort="status">Status</Th>
									<Th sort="responsibility">Responsibility</Th>
									<Th sort="evidence">Evidence</Th>
									<Th sort="owner">Owner</Th>
									<Th sort="target">Target</Th>
									<Th><span class="sr-only">Change</span></Th>
								</tr>
							</thead>
							<tbody class="divide-y divide-border">
								{#each controlView.shown as c (c.controlId)}
									<tr>
										<td>
											<a
												data-row-link
												href={resolve('/(app)/compliance/programs/[id]/controls/[controlId]', {
													id: p.id,
													controlId: c.controlId
												})}
											>
												<span class="font-mono font-semibold">{c.ref}</span>
												{c.name}
											</a>
										</td>
										<td class="text-fg-muted">{c.requirementCount}</td>
										<td>
											<Badge tone={implTone(c.status)}>{label(IMPL_STATUSES, c.status)}</Badge>
										</td>
										<td class="text-fg">
											{label(RESPONSIBILITIES, c.responsibility)}{#if c.thirdParty}: {c.thirdParty}{/if}
										</td>
										<td>
											<span class="text-fg-muted">{c.evidenceCount}</span>
											{#if c.expiredCount > 0}<Badge tone="warning">
													{c.expiredCount} expired
												</Badge>{/if}
											{#if c.testsPassing === true}<Badge tone="success">Tests pass</Badge>{/if}
											{#if c.testsPassing === false}<Badge tone="danger">Test failing</Badge>{/if}
										</td>
										<td class="text-fg-muted">{c.ownerName ?? '—'}</td>
										<td class="text-fg-muted">{c.targetDate ?? '—'}</td>
										<td class="text-right">
											{#if data.canAssess}
												<Button size="sm" onclick={() => edit(c)} aria-label="Change {c.ref}">
													Change
												</Button>
											{/if}
										</td>
									</tr>
								{/each}
							</tbody>
						</Table>
					</Card>
				{/if}
			{:else if value === 'requests'}
				<p class="mb-3 text-sm text-fg-muted">
					Evidence asked of the client. They answer in their portal; nothing becomes evidence until
					you accept it.
				</p>
				{#if data.canAssess && data.controls.length > 0}
					<Card title="Ask for Evidence">
						<form
							method="POST"
							action="?/requestEvidence"
							class="grid gap-3 sm:grid-cols-2"
							use:enhance={toasted()}
						>
							<Field label="For control" for="req-control">
								<Select
									id="req-control"
									name="controlId"
									options={data.controls.map((c) => ({
										value: c.controlId,
										label: `${c.ref} · ${c.name}`
									}))}
								/>
							</Field>
							<Field label="Ask" for="req-contact">
								<Select
									id="req-contact"
									name="contactId"
									options={[{ value: '', label: 'Any approver or admin' }, ...data.contacts]}
								/>
							</Field>
							<Field label="What you need" for="req-title" class="sm:col-span-2">
								<Input
									id="req-title"
									name="title"
									required
									maxlength={300}
									placeholder="Last month's backup report"
								/>
							</Field>
							<Field label="Instructions" for="req-instructions" class="sm:col-span-2">
								<Input id="req-instructions" name="instructions" maxlength={4000} />
							</Field>
							<Field label="Due" for="req-due">
								<Input id="req-due" name="dueOn" type="date" />
							</Field>
							<div class="flex items-end"><Button type="submit" variant="primary">Ask</Button></div>
						</form>
					</Card>
				{/if}
				<Card>
					{#if data.requests.length === 0}
						<p class="text-sm text-fg-muted">No requests yet.</p>
					{:else}
						<ul class="divide-y divide-border" aria-label="Evidence requests">
							{#each data.requests as r (r.id)}
								<li class="flex flex-col gap-2 py-3">
									<div class="flex flex-wrap items-center gap-2">
										<span class="flex-1 text-sm font-medium text-fg">{r.title}</span>
										<Badge
											tone={r.status === 'submitted'
												? 'info'
												: r.status === 'accepted'
													? 'success'
													: r.status === 'open'
														? 'warning'
														: 'neutral'}
										>
											{{
												open: 'Waiting on the client',
												submitted: 'Answered',
												accepted: 'Accepted',
												cancelled: 'Cancelled'
											}[r.status]}
										</Badge>
									</div>
									<p class="text-xs text-fg-subtle">
										{r.controlRef} · {r.contactName ?? 'any approver or admin'}{#if r.dueOn}
											· due {r.dueOn}{/if}
									</p>
									{#if r.status === 'submitted'}
										<div class="rounded-control bg-surface-sunken p-3 text-sm">
											{#if r.response}<p class="whitespace-pre-line text-fg">{r.response}</p>{/if}
											{#if r.fileName}
												<!-- eslint-disable svelte/no-navigation-without-resolve -->
												<a
													href="/compliance/evidence-requests/{r.id}/file"
													class="text-accent hover:underline"
												>
													{r.fileName}
												</a>
												<!-- eslint-enable svelte/no-navigation-without-resolve -->
											{/if}
											<p class="mt-1 text-xs text-fg-subtle">
												From {r.submittedByName ?? 'the client'}
											</p>
										</div>
										{#if data.canAssess}
											<form
												method="POST"
												action="?/decideRequest"
												class="flex flex-wrap items-end gap-2"
												use:enhance={toasted()}
											>
												<input type="hidden" name="requestId" value={r.id} />
												<Field label="Valid until" for="valid-{r.id}">
													<Input id="valid-{r.id}" name="validUntil" type="date" />
												</Field>
												<Field label="Note (to send it back)" for="note-{r.id}">
													<Input id="note-{r.id}" name="note" maxlength={2000} />
												</Field>
												<Button type="submit" name="decision" value="accept" variant="primary">
													Accept as Evidence
												</Button>
												<Button type="submit" name="decision" value="return">Send Back</Button>
											</form>
										{/if}
									{:else if r.status === 'open'}
										{#if r.reviewNote}<p class="text-xs text-fg-muted">
												Sent back: {r.reviewNote}
											</p>{/if}
										{#if data.canAssess}
											<form method="POST" action="?/decideRequest" use:enhance={toasted()}>
												<input type="hidden" name="requestId" value={r.id} />
												<Button
													size="sm"
													variant="ghost"
													type="submit"
													name="decision"
													value="cancel"
												>
													Cancel the Request
												</Button>
											</form>
										{/if}
									{/if}
								</li>
							{/each}
						</ul>
					{/if}
				</Card>
			{:else if value === 'assessments'}
				<div class="mb-3 flex items-center gap-3">
					<p class="flex-1 text-sm text-fg-muted">
						Point-in-time evaluations of a framework. Results start from what the controls suggest;
						completing one freezes its score and raises findings for what wasn't met.
					</p>
					{#if data.canAssess && p.frameworks.length > 0}
						<Button variant="primary" onclick={() => (starting = true)}>Start an Assessment</Button>
					{/if}
				</div>
				<Card>
					{#if data.assessments.length === 0}
						<p class="text-sm text-fg-muted">No assessments yet.</p>
					{:else}
						<ul class="divide-y divide-border" aria-label="Assessments">
							{#each data.assessments as a (a.id)}
								<li class="flex flex-wrap items-center gap-3 py-2.5">
									<div class="min-w-0 flex-1">
										<a
											href={resolve('/(app)/compliance/assessments/[id]', { id: a.id })}
											class="text-sm font-medium text-fg hover:underline"
										>
											{a.name}
										</a>
										<p class="text-xs text-fg-subtle">
											{a.frameworkName}
											{a.version} · {KINDS.find((k) => k.value === a.kind)?.label} · from
											{a.startedOn}{#if a.assessorName}
												· {a.assessorName}{/if}
										</p>
									</div>
									<Badge tone={a.status === 'completed' ? 'success' : 'info'}>
										{a.status === 'completed'
											? `Completed · ${a.score}%`
											: `In Progress · ${a.counts.unanswered} to answer`}
									</Badge>
								</li>
							{/each}
						</ul>
					{/if}
				</Card>
			{:else if value === 'findings'}
				<div class="mb-3 flex flex-wrap items-center gap-3">
					<form method="GET" class="flex items-center gap-2">
						<input type="hidden" name="tab" value="findings" />
						<label class="flex items-center gap-2 text-sm text-fg">
							<input
								type="checkbox"
								name="closed"
								checked={data.closedFindings}
								onchange={(e) => e.currentTarget.form?.requestSubmit()}
							/> Include resolved
						</label>
					</form>
					<!-- eslint-disable svelte/no-navigation-without-resolve -->
					<a
						href="/compliance/programs/{p.id}/poam?closed={data.closedFindings}"
						class="inline-flex items-center gap-1 text-sm text-fg-muted hover:text-fg"
						download
					>
						<Download size={14} /> POA&amp;M
					</a>
					<!-- eslint-enable svelte/no-navigation-without-resolve -->
					{#if data.canAssess}
						<div class="ml-auto">
							<Button onclick={() => editFinding(null)}>Add a Finding</Button>
						</div>
					{/if}
				</div>
				<Card>
					{#if data.findings.length === 0}
						<p class="text-sm text-fg-muted">No open findings.</p>
					{:else}
						<ul class="divide-y divide-border" aria-label="Findings">
							{#each data.findings as f (f.id)}
								<li class="flex flex-wrap items-start gap-3 py-2.5">
									<div class="min-w-0 flex-1">
										<p class="text-sm font-medium text-fg">{f.title}</p>
										<p class="text-xs text-fg-subtle">
											{FINDING_STATUSES.find((s) => s.value === f.status)?.label}{#if f.ownerName}
												· {f.ownerName}{/if}{#if f.dueOn}
												· due {f.dueOn}{/if}{#if f.milestones.length}
												· {f.milestones.filter((m) => m.done).length}/{f.milestones.length} milestones{/if}{#if f.assessmentName}
												· from {f.assessmentName}{/if}
										</p>
									</div>
									{#if f.overdue}<Badge tone="danger">Overdue</Badge>{/if}
									<Badge tone={SEVERITY_TONE[f.severity]}>{f.severity}</Badge>
									{#if f.riskId}
										<a
											href={resolve('/(app)/compliance/risks/[id]', { id: f.riskId })}
											class="text-xs text-accent hover:underline"
										>
											Risk
										</a>
									{:else if data.canAssess && data.canManageRisks}
										<form method="POST" action="?/raiseRisk" use:enhance={toasted()}>
											<input type="hidden" name="findingId" value={f.id} />
											<Button size="sm" variant="ghost" type="submit">Raise a Risk</Button>
										</form>
									{/if}
									{#if data.canAssess}
										<Button size="sm" onclick={() => editFinding(f)} aria-label="Change {f.title}">
											Change
										</Button>
									{/if}
								</li>
							{/each}
						</ul>
					{/if}
				</Card>
			{:else if value === 'details'}
				<Card
					title="Auditor Access"
					description="A read-only link for an auditor: the frameworks, Statement of Applicability, controls and current evidence. It ends on its date, and every view is recorded."
				>
					{#if form && 'auditUrl' in form && form.auditUrl}
						<p
							class="mb-3 rounded-control bg-surface-sunken p-3 font-mono text-xs break-all text-fg"
							aria-label="New audit link"
						>
							{form.auditUrl}
						</p>
					{/if}
					{#if data.auditLinks.length > 0}
						<ul class="mb-3 divide-y divide-border" aria-label="Audit links">
							{#each data.auditLinks as l (l.id)}
								<li class="flex flex-wrap items-center gap-3 py-2 text-sm">
									<span class="flex-1 text-fg">{l.label}</span>
									<span class="text-xs text-fg-subtle">
										until {new Date(l.expiresAt).toLocaleDateString()} · {l.views} view{l.views ===
										1
											? ''
											: 's'}
									</span>
									{#if l.active}
										{#if data.canAssess}
											<form method="POST" action="?/revokeAuditLink" use:enhance={toasted()}>
												<input type="hidden" name="linkId" value={l.id} />
												<Button size="sm" variant="ghost" type="submit">Turn Off</Button>
											</form>
										{/if}
									{:else}
										<Badge>Ended</Badge>
									{/if}
								</li>
							{/each}
						</ul>
					{/if}
					{#if data.canAssess}
						<form
							method="POST"
							action="?/createAuditLink"
							class="flex flex-wrap items-end gap-2"
							use:enhance={toasted()}
						>
							<Field label="For" for="audit-label">
								<Input
									id="audit-label"
									name="label"
									required
									maxlength={200}
									placeholder="Audit firm"
								/>
							</Field>
							<Field label="Days" for="audit-days">
								<Input id="audit-days" name="days" type="number" min="1" max="90" value="14" />
							</Field>
							<Button type="submit">Make a Link</Button>
						</form>
					{/if}
				</Card>
				<Card title="Details">
					<form
						method="POST"
						action="?/details"
						class="grid gap-3 sm:grid-cols-2"
						use:enhance={toasted()}
					>
						<input type="hidden" name="version" value={p.version} />
						<Field label="Name" for="name" class="sm:col-span-2">
							<Input
								id="name"
								name="name"
								required
								maxlength={200}
								value={p.name}
								disabled={!data.canAssess}
							/>
						</Field>
						<Field label="Description" for="description" class="sm:col-span-2">
							<Input
								id="description"
								name="description"
								maxlength={4000}
								value={p.description ?? ''}
								disabled={!data.canAssess}
							/>
						</Field>
						<Field
							label="Scope"
							for="scope"
							class="sm:col-span-2"
							hint="The systems, sites and data it covers."
						>
							<textarea
								id="scope"
								name="scope"
								rows="3"
								maxlength={4000}
								disabled={!data.canAssess}
								class="w-full rounded-control border border-border-strong bg-surface px-3 py-2 text-sm text-fg"
								>{p.scope ?? ''}</textarea
							>
						</Field>
						<Field label="Owner" for="owner">
							<Select
								id="owner"
								name="ownerId"
								value={p.ownerId ?? ''}
								disabled={!data.canAssess}
								options={[
									{ value: '', label: 'Nobody' },
									...(p.ownerId && p.ownerId !== data.me
										? [{ value: p.ownerId, label: p.ownerName ?? 'Current owner' }]
										: []),
									{ value: data.me, label: 'Me' }
								]}
							/>
						</Field>
						<Field label="Status" for="program-status">
							<Select
								id="program-status"
								name="status"
								value={p.status}
								disabled={!data.canAssess}
								options={[
									{ value: 'active', label: 'Active' },
									{ value: 'archived', label: 'Archived' }
								]}
							/>
						</Field>
						{#if data.canAssess}
							<div class="sm:col-span-2"><Button type="submit" variant="primary">Save</Button></div>
						{/if}
					</form>
				</Card>
			{/if}
		{/snippet}
	</Tabs>
</div>

<Dialog
	bind:open={decideOpen}
	title={deciding ? `Does ${deciding.ref} Apply?` : 'Applicability'}
	description="Requirements that don't apply leave the score, and show on the Statement of Applicability with the reason."
>
	<form
		id="decide-form"
		method="POST"
		action="?/applicability"
		class="grid gap-3"
		use:enhance={toasted(() => (decideOpen = false))}
	>
		<input type="hidden" name="requirementIds" value={deciding?.id ?? ''} />
		<Field label="It" for="decide-choice">
			<Select
				id="decide-choice"
				name="applicable"
				bind:value={choice}
				options={[
					{ value: 'yes', label: 'Applies' },
					{ value: 'no', label: "Doesn't apply" },
					{ value: 'default', label: 'As the framework profile says' }
				]}
			/>
		</Field>
		{#if choice === 'no'}
			<Field label="Why not" for="decide-why">
				<Input
					id="decide-why"
					name="justification"
					required
					maxlength={2000}
					value={deciding?.justification ?? ''}
				/>
			</Field>
		{/if}
	</form>
	{#snippet footer()}
		<Button onclick={() => (decideOpen = false)}>Cancel</Button>
		<Button type="submit" form="decide-form" variant="primary">Save</Button>
	{/snippet}
</Dialog>

<Dialog bind:open={editOpen} title={editing ? `${editing.ref} in This Program` : 'Control'}>
	{#if editing}
		<form
			id="control-form"
			method="POST"
			action="?/setControl"
			class="grid gap-3 sm:grid-cols-2"
			use:enhance={toasted(() => (editOpen = false))}
		>
			<input type="hidden" name="controlId" value={editing.controlId} />
			<input type="hidden" name="version" value={editing.version} />
			<Field label="Status" for="impl-status">
				<Select
					id="impl-status"
					name="status"
					value={editing.status}
					options={[...IMPL_STATUSES]}
				/>
			</Field>
			<Field label="Responsibility" for="impl-responsibility">
				<Select
					id="impl-responsibility"
					name="responsibility"
					bind:value={responsibility}
					options={[...RESPONSIBILITIES]}
				/>
			</Field>
			{#if responsibility === 'third_party'}
				<Field label="Third party" for="impl-third" class="sm:col-span-2">
					<Input
						id="impl-third"
						name="thirdParty"
						required
						maxlength={200}
						value={editing.thirdParty ?? ''}
					/>
				</Field>
			{/if}
			<Field label="Owner" for="impl-owner">
				<Select
					id="impl-owner"
					name="ownerId"
					value={editing.ownerId ?? ''}
					options={[
						{ value: '', label: 'Nobody' },
						...(editing.ownerId && editing.ownerId !== data.me
							? [{ value: editing.ownerId, label: editing.ownerName ?? 'Current owner' }]
							: []),
						{ value: data.me, label: 'Me' }
					]}
				/>
			</Field>
			<Field label="Target date" for="impl-target">
				<Input id="impl-target" name="targetDate" type="date" value={editing.targetDate ?? ''} />
			</Field>
			<Field label="How it's done" for="impl-notes" class="sm:col-span-2">
				<textarea
					id="impl-notes"
					name="notes"
					rows="4"
					maxlength={10000}
					class="w-full rounded-control border border-border-strong bg-surface px-3 py-2 text-sm text-fg"
					>{editing.notes ?? ''}</textarea
				>
			</Field>
		</form>
	{/if}
	{#snippet footer()}
		<Button onclick={() => (editOpen = false)}>Cancel</Button>
		<Button type="submit" form="control-form" variant="primary">Save</Button>
	{/snippet}
</Dialog>

<Dialog bind:open={starting} title="Start an Assessment">
	<form
		id="assessment-form"
		method="POST"
		action="?/startAssessment"
		class="grid gap-3"
		use:enhance={toasted()}
	>
		<Field label="Framework" for="as-version">
			<Select
				id="as-version"
				name="versionId"
				options={p.frameworks.map((f) => ({
					value: f.versionId,
					label: `${f.frameworkName} ${f.version}`
				}))}
			/>
		</Field>
		<Field label="Name" for="as-name">
			<Input id="as-name" name="name" required maxlength={200} placeholder="Q4 self-assessment" />
		</Field>
		<Field label="Kind" for="as-kind">
			<Select id="as-kind" name="kind" options={KINDS} />
		</Field>
		<Field
			label="Assessor"
			for="as-assessor"
			hint="An outside assessor's name. Leave empty for you."
		>
			<Input id="as-assessor" name="assessorName" maxlength={200} />
		</Field>
	</form>
	{#snippet footer()}
		<Button onclick={() => (starting = false)}>Cancel</Button>
		<Button type="submit" form="assessment-form" variant="primary">Start It</Button>
	{/snippet}
</Dialog>

<Dialog bind:open={findingOpen} title={finding ? 'Change the Finding' : 'Add a Finding'}>
	<form
		id="finding-form"
		method="POST"
		action="?/saveFinding"
		class="grid gap-3 sm:grid-cols-2"
		use:enhance={toasted(() => (findingOpen = false))}
	>
		<input type="hidden" name="findingId" value={finding?.id ?? ''} />
		<input type="hidden" name="version" value={finding?.version ?? 0} />
		<Field label="Finding" for="f-title" class="sm:col-span-2">
			<Input id="f-title" name="title" required maxlength={300} value={finding?.title ?? ''} />
		</Field>
		<Field label="Details" for="f-description" class="sm:col-span-2">
			<Input
				id="f-description"
				name="description"
				maxlength={10000}
				value={finding?.description ?? ''}
			/>
		</Field>
		<Field label="Severity" for="f-severity">
			<Select
				id="f-severity"
				name="severity"
				value={finding?.severity ?? 'moderate'}
				options={[
					{ value: 'low', label: 'Low' },
					{ value: 'moderate', label: 'Moderate' },
					{ value: 'high', label: 'High' },
					{ value: 'critical', label: 'Critical' }
				]}
			/>
		</Field>
		<Field label="Status" for="f-status">
			<Select
				id="f-status"
				name="status"
				value={finding?.status ?? 'open'}
				options={FINDING_STATUSES}
			/>
		</Field>
		<Field label="Due" for="f-due">
			<Input id="f-due" name="dueOn" type="date" value={finding?.dueOn ?? ''} />
		</Field>
		<Field label="Owner" for="f-owner">
			<Select
				id="f-owner"
				name="ownerId"
				value={finding?.ownerId ?? ''}
				options={[
					{ value: '', label: 'Nobody' },
					...(finding?.ownerId && finding.ownerId !== data.me
						? [{ value: finding.ownerId, label: finding.ownerName ?? 'Current owner' }]
						: []),
					{ value: data.me, label: 'Me' }
				]}
			/>
		</Field>
		<fieldset class="sm:col-span-2">
			<legend class="mb-1 text-sm font-medium text-fg">Milestones</legend>
			<ul class="flex flex-col gap-2" aria-label="Milestones">
				{#each milestones as m, i (i)}
					<li class="flex items-center gap-2">
						<input
							type="checkbox"
							name="milestoneDone"
							value={i}
							bind:checked={m.done}
							aria-label="Done"
						/>
						<Input name="milestone" bind:value={m.title} maxlength={200} aria-label="Milestone" />
						<Input name="milestoneDue" type="date" bind:value={m.dueOn} aria-label="Due" />
					</li>
				{/each}
			</ul>
			<Button
				size="sm"
				variant="ghost"
				onclick={() => milestones.push({ title: '', dueOn: '', done: false })}
			>
				Add a Milestone
			</Button>
		</fieldset>
		<Field
			label="Resolution"
			for="f-resolution"
			class="sm:col-span-2"
			hint="Needed to mark it resolved."
		>
			<Input
				id="f-resolution"
				name="resolution"
				maxlength={4000}
				value={finding?.resolution ?? ''}
			/>
		</Field>
	</form>
	{#snippet footer()}
		<Button onclick={() => (findingOpen = false)}>Cancel</Button>
		<Button type="submit" form="finding-form" variant="primary">Save</Button>
	{/snippet}
</Dialog>
