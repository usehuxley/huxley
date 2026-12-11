/** What an ItemList lists: a workflow, form, script, snippet or dataset. */
export interface FolderItem {
	id: string;
	name: string;
	orgId: string;
	folderId?: string | null;
	/** The engine project it's in, if any. */
	projectId?: string | null;
	/** Installed from a built-in pack: it stays in its System folder. */
	system?: boolean;
}
