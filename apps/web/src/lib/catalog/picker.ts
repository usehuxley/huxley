/** What the catalog picker needs of a product. */
export type PickerProduct = {
	id: string;
	sku: string;
	name: string;
	price?: string | null;
	currency?: string;
	category?: string | null;
};
