// Huxley design system. Import theme tokens separately: `@usehuxley/ui/theme.css`.

export { default as AppShell, type NavItem } from './components/AppShell.svelte';
export { default as Badge, type BadgeTone } from './components/Badge.svelte';
export { default as Button, type ButtonSize, type ButtonVariant } from './components/Button.svelte';
export { default as Card } from './components/Card.svelte';
export { default as CommandPalette, type Command } from './components/CommandPalette.svelte';
export {
	default as DateRangeFilter,
	type DateRangePreset
} from './components/DateRangeFilter.svelte';
export { default as Dialog } from './components/Dialog.svelte';
export { default as Drawer } from './components/Drawer.svelte';
export { default as EmptyState } from './components/EmptyState.svelte';
export { default as ErrorPage, errorCopy, errorDetail } from './components/ErrorPage.svelte';
export { default as Field } from './components/Field.svelte';
export { default as FilterMenu, type FilterOption } from './components/FilterMenu.svelte';
export { default as Input } from './components/Input.svelte';
export { default as SearchBox } from './components/SearchBox.svelte';
export { default as CurrencySelect } from './components/CurrencySelect.svelte';
export { default as MoneyInput } from './components/MoneyInput.svelte';
export {
	CURRENCIES,
	currencyDigits,
	currencySymbol,
	isCurrency,
	parseMoney,
	type Currency
} from './currency';
export { default as Select, type SelectOption } from './components/Select.svelte';
export { default as Switch } from './components/Switch.svelte';
export { default as Pager } from './components/Pager.svelte';
export { default as Table } from './components/Table.svelte';
export { default as Th } from './components/Th.svelte';
export {
	compareCells,
	nextSort,
	PAGE_SIZES,
	TableView,
	type SortDirection,
	type SortValue,
	type TableState
} from './table.svelte';
export { default as Tabs, type TabItem } from './components/Tabs.svelte';
export { default as ThemeToggle, type ThemePreference } from './components/ThemeToggle.svelte';
export { default as Toaster } from './components/Toaster.svelte';
export { default as Workbench } from './components/Workbench.svelte';
export { default as GridBackdrop } from './components/GridBackdrop.svelte';
export { default as HuxleyMark } from './components/HuxleyMark.svelte';
export { default as PdfPages, type PdfPageSize } from './components/PdfPages.svelte';
/** The Huxley robot head, as an image URL. */
export { default as huxleyMarkUrl } from './assets/huxley-mark.png';
export { default as UserMenu } from './components/UserMenu.svelte';
export type { Space, SpaceMenuGroup, SpaceMenuItem } from './workbench';
export { tray, clockTone, clockUsed, type TrayItem, type TrayKind } from './tray.svelte';
export { toast, type Toast, type ToastTone } from './toast.svelte';
export { default as FormRenderer } from './form/FormRenderer.svelte';
export {
	answersOf,
	answersRead,
	DISPLAY_KINDS,
	fieldsOf,
	isDisplay,
	PHONE_PATTERN,
	shownFields,
	TONES,
	type Choice,
	type DisplayKind,
	type Field as FormField,
	type FieldKind,
	type ShowIf,
	type Tone
} from './form/fields';
export { default as ArticleBody } from './components/ArticleBody.svelte';
export { default as ReportBody } from './components/ReportBody.svelte';

export { default as CodeEditor } from './components/CodeEditor.svelte';
export { default as CodeEditorDialog } from './components/CodeEditorDialog.svelte';
export type {
	CodeCompletion,
	CodeDiagnostic,
	CodeLanguage,
	JinjaScope
} from './components/code-editor/types.ts';
