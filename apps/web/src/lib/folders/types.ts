/** What FolderBrowser lists: a workflow, form, script or dataset. */
export interface FolderItem {
	id: string;
	name: string;
	orgId: string;
	folderId?: string | null;
	/** Installed from a built-in pack: it stays in its System folder. */
	system?: boolean;
}
