# Folders

Workflows, forms, scripts, datasets, [snippets](snippets.md), reports, report blocks, widgets and shared dashboards can each be organized into folders (personal dashboards stay out of them). Each kind has its own folders. On its list page, a folder's subfolders are the first rows of the table: click one to open it, and use the breadcrumb above the title to go back up. The folder you're in is in the address (`?folder=`). **Folders / Flat list** switches between browsing folders and one list of everything below the folder (remembered in your browser, per list).

- **Folders belong to an organization** and can be nested. An item is in one folder of its kind and organization, or none.
- **Permissions** are those of the items they hold, at the folder's organization:

  | Folders of | See them        | Make, rename, move, delete them; move items |
  | ---------- | --------------- | ------------------------------------------- |
  | Workflows  | `workflow:read` | `workflow:write`                            |
  | Forms      | `form:submit`   | `form:manage`                               |
  | Scripts    | `script:read`   | `script:manage`                             |
  | Datasets   | `dataset:read`  | `dataset:manage`                            |
  | Snippets   | `snippet:read`  | `snippet:manage`                            |

- **New Folder** makes one in the folder you're in. In a folder, **Rename or Move** and **Delete Folder** change it. Deleting a folder moves what was in it up a level. It never deletes an item.
- **Moving items:** drag a row onto a folder row or the breadcrumb, or tick several and press **Move To…** in the bar that appears.
- **Search and filters** list every match in the folder you're in and below it, each labelled with its folder.
- **The System folder** of each kind holds the items installed from Huxley's built-in packs, each pack's in a subfolder named after it (**System / ConnectWise Automate**, for example). It's always listed first, even before a built-in pack has installed anything of that kind (it's made then, in the installing organization). It and its pack folders can't be renamed, moved or deleted, and you can't add folders or other items to them. Built-in items stay where they are, but can still be edited as usual.
- **Other packs:** what a pack installs goes into **Packs** / _pack name_, in each kind's tree, so the top level isn't crowded by installed packs. **Packs** is always listed after System, with a package icon, even while it's empty. Both are ordinary folders: rename, move or delete them like any other (a later install makes them again if needed). Folders made at the top level by earlier installs were moved under Packs.
- **Counts include subfolders:** a folder row's number counts everything below it.

## Tags

Workflows, forms, scripts, datasets, snippets, reports, report blocks, widgets and shared dashboards can also carry **tags**: the same shared tags as organizations, managed under **Settings → Fields & Tags** (anyone with `tag:manage` can make one). Tags cut across folders and organizations, and they aren't part of an item's versions, so tagging a workflow needs no draft or publish. Built-in items can be tagged too. Personal dashboards take no tags, as they stay out of folders and projects (`409`): share one first.

- Each row shows its tags; click one to list just those. The **Tags** filter chooses several, with how many items carry each.
- **+ Tag** on a row (when you point at it), or tick several and press **Tags…**: tick or untick tags for them. With `tag:manage`, **New tag** makes one as it's applied.
- An item's own page (a form's **Edit** page) has a **Tags** button at the top, showing how many it has. It opens the same Tags drawer as the list: tick tags on and off, or add one by name (with `tag:manage`, a new tag).
- Seeing and changing an item's tags takes the same permissions as its folders (the table above).
- In files, tags travel by name: [Git sync](git-sync.md#what-s-written) and `huxley sync pull` write them as `tags` (a workflow's as `metadata.tags`), and `huxley sync push` and `huxley workflows push` set them from the files.

## Projects

[Engine projects](engine-projects.md) group items you work on together, across kinds and folders. They sit beside folders: an item keeps its folder when it joins a project. Each row shows its project, and clicking it opens the project's page, which lists the project's items. **Add to Project…** and **Remove from Project** are in each row's ⋮ menu and in the bar for selected items.

## API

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
