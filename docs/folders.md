# Folders and tags

Folders and tags keep the things you build in the Engine tidy. **Folders** file each kind of item, such as workflows or forms, in a tree, like folders on your computer. **Tags** are labels that cut across folders, such as "Onboarding" or "Microsoft 365", so you can find related items wherever they're filed.

**Who this is for:** automation builders, and anyone browsing the Engine's lists.

**Before you start:** you see a kind's folders if you can see that kind of item, and you change them if you can change it. See [Permissions](#permissions). Creating new tags needs permission to create, rename and delete tags (`tag:manage`).

## How folders work

- Workflows, forms, scripts, snippets, datasets, reports, report blocks, widgets and shared dashboards each have their **own folder tree**, on their list page under **Engine**. Personal dashboards stay out of folders.
- **Folders belong to an organization** and can be nested. An item is in one folder of its kind and organization, or none.
- **Deleting a folder never deletes an item.** What was in it moves up a level.
- **The System folder** comes first in each tree. It holds the items installed from Huxley's built-in packs, each pack in a subfolder named after it, such as **System / ConnectWise Automate**. It and its pack folders can't be renamed, moved or deleted, and you can't add anything to them. You can still edit the items in them.
- **The Packs folder** comes next, with a package icon. What other [packs](packs.md) install goes into **Packs / _pack name_**. These are ordinary folders: rename, move or delete them like any other (a later install makes them again if needed).

## Browse folders

1. Open a list, such as **Engine → Workflows**.
2. Folders are the first rows of the table. Click one to open it. Each folder row counts everything below it.
3. Use the breadcrumb above the title to go back up.

**Folders** / **Flat list** (above the table, on the right) switches between browsing folders and one list of everything below the folder you're in. Huxley remembers your choice for each list.

Searching or filtering lists every match in the folder you're in and below it, each labelled with its folder.

<Screenshot alt="Engine → Workflows inside a folder: the breadcrumb above the title, subfolder rows with their item counts at the top of the table, workflow rows below with tags and a project chip, and the Folders / Flat list switch and New Folder button" />

## Create, rename or delete a folder

- **New folder:** open the folder you want it in, click **New Folder**, type the **Folder name** and click **Save**.
- **Rename or move:** open the folder, click **Rename or Move**, change the **Folder name** or the folder it's **Inside**, and click **Save**.
- **Delete:** open the folder and click **Delete Folder**. Its contents move up a level.

## Move items into a folder

- **Drag** a row onto a folder row, or onto a folder in the breadcrumb.
- Or open a row's ⋮ menu and choose **Move To…**.
- To move several, tick them and click **Move To…** in the bar that appears.

<Video title="Organising workflows with folders and tags" summary="45s: on Engine → Workflows, make an Onboarding folder, drag two workflows into it, tick both and add the tag Microsoft 365, then filter the list by that tag" />

## Tags

Tags are shared across Huxley: the same tags as organizations use, managed under **Settings → Fields & Tags**. Tags aren't part of an item's versions, so tagging a workflow needs no draft or publish. Built-in items can be tagged too.

- **One item from its list:** point at the row and click **+ Tag**, then tick or untick tags.
- **Several items:** tick them and click **Tags…** in the bar that appears.
- **From the item's own page:** click **Tags** at the top of its editor (it shows how many it has).
- **A new tag:** with `tag:manage`, type it under **New tag** in the tags panel; it's made and applied at once.

To find tagged items, click a tag on any row, or use the **Tags** filter to choose several. It shows how many items carry each.

## Engine projects

[Engine projects](engine-projects.md) group items you work on together, across kinds and folders. They sit beside folders: an item keeps its folder when it joins a project. Each row shows its project; click it to open the project's page. **Add to Project…** and **Remove from Project** are in each row's ⋮ menu and in the bar for selected items.

## Reference

### Permissions

Folder permissions are those of the items they hold, at the folder's organization. Seeing and changing an item's tags takes the same permissions.

| Folders of | See them | Make, rename, move, delete them; move items |
| --- | --- | --- |
| Workflows | `workflow:read` | `workflow:write` |
| Forms | `form:submit` | `form:manage` |
| Scripts | `script:read` | `script:manage` |
| Datasets | `dataset:read` | `dataset:manage` |
| Snippets | `snippet:read` | `snippet:manage` |
| Reports, report blocks | `report:read` | `report:manage` |
| Widgets, dashboards | `dashboard:read` | `dashboard:manage` |

### Tags in files

In files, tags travel by name: [Git sync](git-sync.md) and `huxley sync pull` write them as `tags` (a workflow's as `metadata.tags`), and `huxley sync push` and `huxley workflows push` set them from the files. Personal dashboards take no tags (`409`): share one first.

### Addresses

The folder you're in is in the address (`?folder=`).

### API

|                                        |                                                                                                                                                |
| -------------------------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------- |
| `GET /api/v1/folders?kind=form`        | Folders of a kind (`workflow`, `form`, `script`, `dataset`, `snippet`, `report`, `report_block`, `widget` or `dashboard`), with how many items each holds directly                              |
| `POST /api/v1/folders`                 | `{ "kind": "form", "orgId": ..., "folder": { "name": "HR", "parentId": null } }`                                                               |
| `PATCH /api/v1/folders/{id}`           | `{ "name": ..., "parentId": ... }`: rename or move                                                                                             |
| `DELETE /api/v1/folders/{id}`          | Delete; what was in it moves up                                                                                                                |
| `POST /api/v1/folders/move`            | `{ "kind": "form", "itemIds": [...], "folderId": ... }` (`null`: unfiled), 1 to 500 items                                                      |
| `GET /api/v1/folders/tags?kind=form`   | `[{ "itemId", "tagId" }]` for every item of the kind you can see (the tags themselves: `GET /api/v1/tags`)                                     |
| `POST /api/v1/folders/tags`            | `{ "kind": "form", "itemIds": [...], "tagId": ..., "remove": false }`, 1 to 500 items                                                          |
| `PUT /api/v1/folders/tags/{kind}/{id}` | `{ "names": [...] }`: the item's tags become exactly these, by name. New names become tags with `tag:manage`, and are refused (422) without it |

One item's tags are also at `/api/v1/entities/{kind}/{id}/tags` (`GET`, and `PUT`/`DELETE` `.../tags/{tagId}`), as for organizations.

Each workflow, form, script, dataset and snippet has `folderId`, `projectId` (its [engine project](engine-projects.md)) and `system` (installed from a built-in pack).
