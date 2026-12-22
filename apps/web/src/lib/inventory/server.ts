import { fail, redirect, type RequestEvent } from '@sveltejs/kit';
import { formString } from '#lib/forms.ts';
import { serialList } from '#lib/inventory/labels.ts';
import { api } from '#lib/server/api.ts';
import { problemMessage } from '#lib/server/problems.ts';

type RefType = 'ticket' | 'project';
type User = { activeModules: string[]; grantedPermissions: string[] };

/**
 * Parts on a ticket or project, what can be taken (for those who take parts)
 * and what can be bought for it (for those who draft purchase orders).
 */
export async function partsFor(event: RequestEvent, refType: RefType, refId: string, user: User) {
	if (
		!user.activeModules.includes('inventory') ||
		!user.grantedPermissions.includes('inventory:read')
	) {
		return null;
	}
	const client = api(event);
	const canWrite = user.grantedPermissions.includes('inventory:write');
	const canBuy = user.grantedPermissions.includes('procurement:write');
	const seesOrders = user.grantedPermissions.includes('procurement:read');
	const [allocations, onOrder, items, locations, vendors] = await Promise.all([
		client.GET('/api/v1/inventory/allocations', { params: { query: { refType, refId } } }),
		seesOrders
			? client.GET('/api/v1/purchase-orders/on-order', { params: { query: { refType, refId } } })
			: null,
		canWrite || canBuy ? client.GET('/api/v1/inventory/items') : null,
		canWrite ? client.GET('/api/v1/inventory/locations') : null,
		canBuy ? client.GET('/api/v1/vendors') : null
	]);
	const all = items?.data ?? [];
	return {
		refType,
		allocations: allocations.data ?? [],
		// Bought for it and still to arrive.
		onOrder: onOrder?.data ?? [],
		items: canWrite
			? all
					.filter((i) => Number(i.available) > 0)
					.map((i) => ({
						id: i.id,
						orgId: i.orgId,
						label: `${i.name} · ${i.sku} (${Number(i.available)} available)`,
						tracking: i.tracking
					}))
			: [],
		locations: (locations?.data ?? []).map((l) => ({
			value: l.id,
			orgId: l.orgId,
			label: l.parentName ? `${l.parentName} › ${l.name}` : l.name
		})),
		canWrite,
		// Stocked items to order from a vendor of the same organization.
		buy: canBuy
			? {
					items: all.map((i) => ({
						id: i.id,
						orgId: i.orgId,
						label: `${i.name} · ${i.sku}`,
						tracking: i.tracking
					})),
					vendors: (vendors?.data ?? [])
						.filter((v) => v.active)
						.map((v) => ({ value: v.id, label: v.name, orgId: v.orgId }))
				}
			: null
	};
}

/**
 * Form action: drafts a purchase order for a stocked item, bought for the
 * ticket or project (allocated to it when it arrives), and opens it.
 */
export async function buyPart(event: RequestEvent, refType: RefType, refId: string) {
	const form = await event.request.formData();
	const itemId = formString(form, 'itemId');
	const item = await api(event).GET('/api/v1/inventory/items/{id}', {
		params: { path: { id: itemId } }
	});
	if (!item.data) return fail(404, { message: 'That item isn’t stocked.' });
	const { data, error, response } = await api(event).POST('/api/v1/purchase-orders', {
		body: {
			orgId: item.data.item.orgId,
			order: {
				vendorId: formString(form, 'vendorId'),
				lines: [
					{
						itemId,
						quantity: formString(form, 'quantity').trim() || '1',
						forRefType: refType,
						forRefId: refId
					}
				]
			}
		}
	});
	if (!data) {
		return fail(response.status, { message: problemMessage(error, 'Could not start the order.') });
	}
	redirect(303, `/purchasing/${data.id}`);
}

/** Form action: takes a part for the ticket or project. */
export async function addPart(event: RequestEvent, refType: RefType, refId: string) {
	const form = await event.request.formData();
	const quantity = formString(form, 'quantity').trim();
	const { data, error, response } = await api(event).POST('/api/v1/inventory/allocations', {
		body: {
			itemId: formString(form, 'itemId'),
			locationId: formString(form, 'locationId'),
			quantity: quantity || null,
			lot: formString(form, 'lot') || null,
			serials: serialList(formString(form, 'serials')),
			refType,
			refId,
			note: formString(form, 'note') || null,
			consume: form.get('consume') === 'on'
		}
	});
	if (!data) {
		return fail(response.status, { message: problemMessage(error, 'Could not take the part.') });
	}
	return { message: data.status === 'consumed' ? 'Part used.' : 'Part set aside.' };
}

/** Form action: a part set aside was used, or isn't needed. */
export async function closePart(event: RequestEvent) {
	const form = await event.request.formData();
	const id = formString(form, 'allocationId');
	const params = { params: { path: { id } } };
	const used = formString(form, 'to') === 'consume';
	const { data, error, response } = used
		? await api(event).POST('/api/v1/inventory/allocations/{id}/consume', params)
		: await api(event).POST('/api/v1/inventory/allocations/{id}/release', params);
	if (!data) {
		return fail(response.status, { message: problemMessage(error, 'Could not change it.') });
	}
	return { message: used ? 'Part used.' : 'Part put back.' };
}
