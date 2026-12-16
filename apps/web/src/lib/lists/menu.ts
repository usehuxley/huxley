// Menu item classes for the engine's ⋮ menus (item lists, editors, Studio).
// The tone sets the colour once, so it can't lose to a base `text-fg`:
// Archive is orange (caution), Delete red (danger), everything else plain.

export type MenuTone = 'default' | 'archive' | 'delete';

const TONE: Record<MenuTone, string> = {
	default: 'text-fg',
	archive: 'text-caution',
	delete: 'text-danger'
};

/** A button in a popover menu (an editor's ⋮). */
export const menuButton = (tone: MenuTone = 'default') =>
	`flex w-full items-center gap-2.5 rounded-control px-2 py-1.5 text-left text-[13px] hover:bg-surface-sunken ${TONE[tone]}`;

/** A bits-ui `DropdownMenu.Item` (a list row's ⋮). */
export const menuItem = (tone: MenuTone = 'default') =>
	`flex cursor-default items-center gap-2.5 rounded-control px-2 py-1.5 text-left text-[13px] outline-none data-highlighted:bg-surface-sunken ${TONE[tone]}`;
