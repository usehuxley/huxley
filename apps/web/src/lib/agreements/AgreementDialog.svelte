<script lang="ts">
	// The form to add or change an agreement, shared by an organization's
	// Agreements tab and the Agreements list (which picks the organization).
	import { enhance, type SubmitFunction } from '$app/forms';
	import { page } from '$app/state';
	import { Plus, Trash2 } from '@lucide/svelte';
	import { Button, Dialog, Field, Input, Select, toast, CurrencySelect } from '@usehuxley/ui';
	import type { components } from '@usehuxley/api-client';
	import ProductPicker from '#lib/catalog/ProductPicker.svelte';
	import { money } from '#lib/sales/labels.ts';
	import { AGREEMENT_STATUSES as STATUS, KINDS, type AgreementKind } from './coverage.ts';

	type Agreement = components['schemas']['Agreement'];
	type WorkType = components['schemas']['WorkType'];
	type AssetType = components['schemas']['AssetType'];
	type Product = components['schemas']['CatalogProduct'];
	type Status = components['schemas']['AgreementStatus'];
	type LineBilling = components['schemas']['AgreementLineBilling'];

	type Props = {
		workTypes: WorkType[];
		assetTypes: AssetType[];
		products: Product[];
		slaPolicies: { id: string; name: string }[];
		errors: Record<string, string>;
		/** The save action; it gets `agreement` (JSON), `agreementId` when changing one, and `orgId` when picking. */
		action: string;
		/** The delete action, for drafts; none hides Delete Draft. */
		deleteAction?: string;
		/** When set, a new agreement asks which of these organizations it's for. */
		orgs?: { id: string; name: string }[];
	};
	let { workTypes, assetTypes, products, slaPolicies, errors, action, deleteAction, orgs }: Props =
		$props();

	const BILLING: { value: LineBilling; label: string }[] = [
		{ value: 'monthly', label: 'Monthly' },
		{ value: 'quarterly', label: 'Quarterly' },
		{ value: 'annual', label: 'Annual' }
	];
	// The catalog's recurring products can be added as lines (a one-time
	// product goes on a quote or an invoice, not a recurring fee).
	let productById = $derived(new Map(products.map((p) => [p.id, p])));
	// Lines' costs are for those who may see costs (cost:read), as on the
	// catalog; the API ignores a cost from anyone without it there.
	let seesCosts = $derived(
		(
			(page.data.user as { grantedPermissions?: string[] } | undefined)?.grantedPermissions ?? []
		).includes('cost:read')
	);
	let recurring = $derived(products.filter((p) => p.billing !== 'one_time'));
	const billingOf = (p: Product): LineBilling => (p.billing === 'one_time' ? 'monthly' : p.billing);
	/** A line for `p`, at its price (the line follows the catalog's) and billing. */
	function addProduct(p: Product) {
		lines = [
			...lines,
			{
				productId: p.id,
				description: p.name,
				quantity: '1',
				unitPrice: '',
				unitCost: '',
				billing: billingOf(p)
			}
		];
	}
	/** A line's product changed: its name and billing, unless already set. */
	function chooseProduct(i: number, id: string) {
		const p = productById.get(id);
		const l = lines[i];
		if (!p || !l) return;
		if (!l.description.trim()) l.description = p.name;
		l.billing = billingOf(p);
		// Another product: its own cost, unless one is typed again.
		l.unitCost = '';
	}
	/**
	 * The line's cost and margin, for those who see costs: the cost typed
	 * in (sc-297), else the cost it was saved with (sc-281) while its
	 * product stays the same, else the product's cost today (what it'll be
	 * saved with).
	 */
	function costOf(l: (typeof lines)[number]): string | null {
		const p = l.productId ? productById.get(l.productId) : undefined;
		const saved = l.savedCost && l.productId === l.savedProductId ? l.savedCost : null;
		const typed =
			l.unitCost.trim() && Number.isFinite(Number(l.unitCost)) ? l.unitCost.trim() : null;
		const unitCost = typed ?? saved ?? p?.cost;
		if (!unitCost) return null;
		const price = Number(l.unitPrice.trim() || p?.price || NaN);
		const cost = Number(unitCost);
		const margin =
			Number.isFinite(price) && price > 0
				? ` · ${Math.round(((price - cost) / price) * 100)}% margin`
				: '';
		return `Cost ${money(unitCost, p?.currency ?? currency)} each${margin}`;
	}
	const covers = (k: AgreementKind) => k === 'managed' || k === 'block_hours';
	let orgId = $state('');
	// The agreement being added or changed.
	let open = $state(false);
	let editing = $state<Agreement | null>(null);
	let name = $state('');
	let kind = $state<AgreementKind>('managed');
	let status = $state<Status>('draft');
	let startsOn = $state('');
	let endsOn = $state('');
	let currency = $state('USD');
	let priority = $state('0');
	let increment = $state('1');
	let coversAll = $state(true);
	let chosenWorkTypes: string[] = $state([]);
	let chosenAssetTypes: string[] = $state([]);
	let allowanceHours = $state('');
	let autoRenew = $state(false);
	let noticeDays = $state('30');
	let notes = $state('');
	let slaPolicyId = $state('');
	let defaultRate = $state('');
	let rates: { workTypeId: string; hourlyRate: string }[] = $state([]);
	// `id`, `savedProductId` and `savedCost`: the saved line it came from,
	// which keeps its cost while its product stays the same. `unitCost`:
	// the cost field (for those who see costs), starting at the saved cost.
	let lines: {
		id?: string;
		savedProductId?: string;
		savedCost?: string | null;
		productId: string;
		description: string;
		quantity: string;
		unitPrice: string;
		unitCost: string;
		billing: LineBilling;
	}[] = $state([]);

	/** Opens the dialog to add an agreement (null) or change one. */
	export function start(a: Agreement | null) {
		orgId = '';
		editing = a;
		name = a?.name ?? '';
		kind = a?.kind ?? 'managed';
		status = a?.status ?? 'draft';
		startsOn = a?.startsOn ?? new Date().toISOString().slice(0, 10);
		endsOn = a?.endsOn ?? '';
		currency = a?.currency ?? 'USD';
		priority = String(a?.priority ?? 0);
		increment = String(a?.billingIncrement ?? 1);
		coversAll = a?.coversAllWorkTypes ?? true;
		chosenWorkTypes = [...(a?.workTypeIds ?? [])];
		chosenAssetTypes = [...(a?.assetTypeIds ?? [])];
		const allowance = a?.kind === 'block_hours' ? a.blockMinutes : a?.monthlyMinutes;
		allowanceHours = allowance ? String(allowance / 60) : '';
		autoRenew = a?.autoRenew ?? false;
		noticeDays = String(a?.renewalNoticeDays ?? 30);
		notes = a?.notes ?? '';
		slaPolicyId = a?.slaPolicyId ?? '';
		defaultRate = a?.rates.find((r) => !r.workTypeId)?.hourlyRate ?? '';
		rates = (a?.rates ?? [])
			.filter((r) => r.workTypeId)
			.map((r) => ({ workTypeId: r.workTypeId ?? '', hourlyRate: r.hourlyRate }));
		lines = (a?.lines ?? []).map((l) => ({
			id: l.id,
			savedProductId: l.productId ?? '',
			savedCost: l.unitCost ?? null,
			productId: l.productId ?? '',
			description: l.description,
			quantity: l.quantity,
			unitPrice: l.unitPrice ?? '',
			unitCost: l.unitCost ?? '',
			billing: l.billing
		}));
		open = true;
	}

	let allowanceMinutes = $derived(
		allowanceHours.trim() ? Math.round(Number(allowanceHours) * 60) : null
	);
	let agreementJson = $derived(
		JSON.stringify({
			name,
			kind,
			status,
			startsOn,
			endsOn: endsOn || null,
			currency,
			priority: Number(priority) || 0,
			billingIncrement: Number(increment) || 1,
			coversAllWorkTypes: covers(kind) ? coversAll : true,
			workTypeIds: covers(kind) && !coversAll ? chosenWorkTypes : [],
			assetTypeIds: covers(kind) ? chosenAssetTypes : [],
			monthlyMinutes: kind === 'managed' ? allowanceMinutes : null,
			blockMinutes: kind === 'block_hours' ? allowanceMinutes : null,
			autoRenew,
			renewalNoticeDays: Number(noticeDays) || 0,
			notes,
			slaPolicyId: slaPolicyId || null,
			rates: [
				...(defaultRate.trim() ? [{ hourlyRate: defaultRate }] : []),
				...rates.filter((r) => r.workTypeId && r.hourlyRate.trim())
			],
			lines: lines
				.filter((l) => l.productId || l.description.trim())
				.map((l) => ({
					...(l.id ? { id: l.id } : {}),
					productId: l.productId || null,
					description: l.description.trim() || null,
					quantity: l.quantity,
					unitPrice: l.unitPrice.trim() || null,
					// Empty: the product's cost today. Sent only by those who
					// see costs; for others the line keeps its saved cost.
					...(seesCosts
						? {
								unitCost:
									l.unitCost.trim() ||
									(l.productId ? productById.get(l.productId)?.cost : null) ||
									null
							}
						: {}),
					billing: l.billing
				})),
			...(editing ? { version: editing.version } : {})
		})
	);

	function toggle(list: string[], id: string, on: boolean): string[] {
		return on ? [...list, id] : list.filter((x) => x !== id);
	}

	const done =
		(after?: () => void): SubmitFunction =>
		() =>
		async ({ result, update }) => {
			await update({ reset: false });
			if (result.type === 'success') {
				const saved =
					(result.data as { agreement?: { saved?: string } } | undefined)?.agreement?.saved ??
					'Saved.';
				toast.push({ title: saved, tone: 'success' });
				after?.();
			} else if (result.type === 'failure') {
				const failure = result.data as { agreement?: { message?: string } } | undefined;
				toast.push({
					title: failure?.agreement?.message ?? 'Something went wrong.',
					tone: 'danger'
				});
			}
		};
</script>

<Dialog bind:open title={editing ? `Edit ${editing.name}` : 'New Agreement'}>
	<form method="POST" {action} class="flex flex-col gap-4" use:enhance={done(() => (open = false))}>
		{#if editing}<input type="hidden" name="agreementId" value={editing.id} />{/if}
		<input type="hidden" name="agreement" value={agreementJson} />
		{#if orgs && !editing}
			<Field label="Organization" for="ag-org" error={errors.orgId}>
				<Select
					id="ag-org"
					name="orgId"
					bind:value={orgId}
					required
					placeholder="Choose a client or provider"
					options={orgs.map((o) => ({ value: o.id, label: o.name }))}
				/>
			</Field>
		{/if}
		<div class="grid gap-3 sm:grid-cols-2">
			<Field label="Agreement name" for="ag-name" error={errors.name}>
				<Input id="ag-name" bind:value={name} required maxlength={200} />
			</Field>
			<Field label="Kind" for="ag-kind" error={errors.kind}>
				<Select id="ag-kind" bind:value={kind} options={KINDS} />
			</Field>
			<Field label="Status" for="ag-status" error={errors.status}>
				<Select id="ag-status" bind:value={status} options={STATUS} />
			</Field>
			<Field label="Currency" for="ag-currency" error={errors.currency}>
				<CurrencySelect id="ag-currency" bind:value={currency} />
			</Field>
			<Field label="Starts" for="ag-starts" error={errors.startsOn}>
				<Input id="ag-starts" type="date" bind:value={startsOn} required />
			</Field>
			<Field label="Ends" for="ag-ends" hint="Leave empty if it's ongoing" error={errors.endsOn}>
				<Input id="ag-ends" type="date" bind:value={endsOn} />
			</Field>
		</div>

		{#if covers(kind)}
			<fieldset class="flex flex-col gap-2">
				<legend class="mb-1 text-sm font-medium text-fg">What it covers</legend>
				<label class="flex items-center gap-2 text-sm text-fg">
					<input type="checkbox" bind:checked={coversAll} /> All work types
				</label>
				{#if !coversAll}
					<div class="flex flex-wrap gap-x-4 gap-y-1" role="group" aria-label="Covered work types">
						{#each workTypes as w (w.id)}
							<label class="flex items-center gap-2 text-sm text-fg">
								<input
									type="checkbox"
									checked={chosenWorkTypes.includes(w.id)}
									onchange={(e) =>
										(chosenWorkTypes = toggle(chosenWorkTypes, w.id, e.currentTarget.checked))}
								/>
								{w.name}
							</label>
						{/each}
					</div>
					{#if errors.workTypeIds}<p class="text-sm text-danger">{errors.workTypeIds}</p>{/if}
				{/if}
				{#if assetTypes.length > 0}
					<p class="mt-1 text-sm text-fg-muted">
						Only tickets about these kinds of asset (none ticked: any ticket):
					</p>
					<div class="flex flex-wrap gap-x-4 gap-y-1" role="group" aria-label="Covered asset types">
						{#each assetTypes as t (t.id)}
							<label class="flex items-center gap-2 text-sm text-fg">
								<input
									type="checkbox"
									checked={chosenAssetTypes.includes(t.id)}
									onchange={(e) =>
										(chosenAssetTypes = toggle(chosenAssetTypes, t.id, e.currentTarget.checked))}
								/>
								{t.name}
							</label>
						{/each}
					</div>
				{/if}
				<div class="w-56">
					<Field
						label={kind === 'block_hours' ? 'Hours in the block' : 'Hours included a month'}
						for="ag-allowance"
						hint={kind === 'managed' ? 'Leave empty for unlimited' : undefined}
						error={errors.blockMinutes ?? errors.monthlyMinutes}
					>
						<Input id="ag-allowance" bind:value={allowanceHours} inputmode="decimal" />
					</Field>
				</div>
			</fieldset>
		{/if}

		<fieldset class="flex flex-col gap-2">
			<legend class="mb-1 text-sm font-medium text-fg">Rates for billable time (per hour)</legend>
			<div class="grid gap-3 sm:grid-cols-2">
				<Field label="Default rate" for="ag-rate" error={errors['rates/0/hourlyRate']}>
					<Input id="ag-rate" bind:value={defaultRate} inputmode="decimal" placeholder="0.00" />
				</Field>
				<Field
					label="Billing increment (minutes)"
					for="ag-increment"
					error={errors.billingIncrement}
				>
					<Input id="ag-increment" bind:value={increment} inputmode="numeric" />
				</Field>
			</div>
			{#each rates as r, i (i)}
				<div class="flex items-end gap-2" role="group" aria-label="Rate {i + 1}">
					<div class="min-w-0 flex-1">
						<Field label="Work type" for="rate-wt-{i}">
							<Select
								id="rate-wt-{i}"
								bind:value={r.workTypeId}
								options={[
									{ value: '', label: 'Choose' },
									...workTypes.map((w) => ({ value: w.id, label: w.name }))
								]}
							/>
						</Field>
					</div>
					<div class="w-28">
						<Field label="Rate" for="rate-{i}">
							<Input id="rate-{i}" bind:value={r.hourlyRate} inputmode="decimal" />
						</Field>
					</div>
					<button
						type="button"
						class="pb-2 text-fg-subtle hover:text-danger"
						aria-label="Remove rate {i + 1}"
						onclick={() => (rates = rates.filter((_, j) => j !== i))}
					>
						<Trash2 size={16} />
					</button>
				</div>
			{/each}
			<div>
				<Button
					size="sm"
					variant="secondary"
					onclick={() => (rates = [...rates, { workTypeId: '', hourlyRate: '' }])}
				>
					<Plus size={14} /> A Rate for a Work Type
				</Button>
			</div>
		</fieldset>

		<fieldset class="flex flex-col gap-2">
			<legend class="mb-1 text-sm font-medium text-fg">Recurring lines (the fee)</legend>
			{#each lines as l, i (i)}
				<div
					class="grid gap-2 rounded-md border border-border p-2 sm:grid-cols-2"
					role="group"
					aria-label="Line {i + 1}"
				>
					{#if products.length > 0}
						<Field label="Product" for="line-product-{i}" error={errors[`lines/${i}/productId`]}>
							<Select
								id="line-product-{i}"
								bind:value={l.productId}
								onchange={(e: Event) =>
									chooseProduct(i, (e.currentTarget as HTMLSelectElement).value)}
								options={[
									{ value: '', label: 'None (describe it)' },
									...products.map((p) => ({ value: p.id, label: `${p.name} (${p.sku})` }))
								]}
							/>
						</Field>
					{/if}
					<Field label="Description" for="line-desc-{i}" error={errors[`lines/${i}/description`]}>
						<Input id="line-desc-{i}" bind:value={l.description} maxlength={500} />
					</Field>
					<Field label="Quantity" for="line-qty-{i}" error={errors[`lines/${i}/quantity`]}>
						<Input id="line-qty-{i}" bind:value={l.quantity} inputmode="decimal" />
					</Field>
					<Field
						label="Unit price"
						for="line-price-{i}"
						hint={l.productId ? "Empty: the product's price" : undefined}
						error={errors[`lines/${i}/unitPrice`]}
					>
						<Input
							id="line-price-{i}"
							bind:value={l.unitPrice}
							inputmode="decimal"
							placeholder={productById.get(l.productId)?.price ?? '0.00'}
						/>
					</Field>
					<Field label="Billed" for="line-billing-{i}">
						<Select id="line-billing-{i}" bind:value={l.billing} options={BILLING} />
					</Field>
					{#if seesCosts}
						<Field
							label="Unit cost"
							for="line-cost-{i}"
							hint={l.productId ? "Empty: the product's cost" : undefined}
							error={errors[`lines/${i}/unitCost`]}
						>
							<Input
								id="line-cost-{i}"
								bind:value={l.unitCost}
								inputmode="decimal"
								placeholder={productById.get(l.productId)?.cost ?? '0.00'}
							/>
						</Field>
					{/if}
					<div class="flex items-end justify-between gap-2">
						<span class="pb-2 text-[12.5px] text-fg-subtle">{costOf(l) ?? ''}</span>
						<Button
							size="sm"
							variant="ghost"
							onclick={() => (lines = lines.filter((_, j) => j !== i))}
						>
							<Trash2 size={14} /> Remove Line
						</Button>
					</div>
				</div>
			{/each}
			<div class="flex flex-wrap items-center gap-2">
				{#if recurring.length > 0}
					<ProductPicker id="ag-add-product" products={recurring} {currency} onpick={addProduct} />
				{/if}
				<Button
					size="sm"
					variant="secondary"
					onclick={() =>
						(lines = [
							...lines,
							{
								productId: '',
								description: '',
								quantity: '1',
								unitPrice: '',
								unitCost: '',
								billing: 'monthly'
							}
						])}
				>
					<Plus size={14} /> Add a Line
				</Button>
			</div>
		</fieldset>

		<div class="grid gap-3 sm:grid-cols-3">
			{#if slaPolicies.length > 0}
				<Field label="SLA" for="ag-sla" hint="New tickets get it" error={errors.slaPolicyId}>
					<Select
						id="ag-sla"
						bind:value={slaPolicyId}
						options={[
							{ value: '', label: 'None' },
							...slaPolicies.map((p) => ({ value: p.id, label: p.name }))
						]}
					/>
				</Field>
			{/if}
			<Field label="Priority" for="ag-priority" hint="Lower goes first" error={errors.priority}>
				<Input id="ag-priority" bind:value={priority} inputmode="numeric" />
			</Field>
			<Field label="Renewal notice (days)" for="ag-notice" error={errors.renewalNoticeDays}>
				<Input id="ag-notice" bind:value={noticeDays} inputmode="numeric" />
			</Field>
			<label class="flex items-end gap-2 pb-2 text-sm text-fg">
				<input type="checkbox" bind:checked={autoRenew} /> Renews automatically
			</label>
		</div>
		<Field label="Notes" for="ag-notes" error={errors.notes}>
			<textarea
				id="ag-notes"
				bind:value={notes}
				rows="2"
				maxlength="4000"
				class="w-full rounded-md border border-border bg-surface px-3 py-2 text-sm text-fg"
			></textarea>
		</Field>
		<div class="flex justify-between gap-2">
			<div>
				{#if editing && editing.status === 'draft' && deleteAction}
					<Button type="submit" variant="danger" formaction={deleteAction}>Delete Draft</Button>
				{/if}
			</div>
			<div class="flex gap-2">
				<Button variant="ghost" onclick={() => (open = false)}>Cancel</Button>
				<Button type="submit" variant="primary">Save</Button>
			</div>
		</div>
	</form>
</Dialog>
