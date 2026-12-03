# Folders

Workflows, forms, scripts, datasets and [snippets](snippets.md) can each be organized into folders. Each kind has its own folder tree, shown beside its list. Folders with subfolders start collapsed: open one with its arrow (or by double-clicking it). What's open is remembered in your browser, per list.

- **Folders belong to an organization** and can be nested. An item is in one folder of its kind and organization, or none (**Unfiled**).
- **Permissions** are those of the items they hold, at the folder's organization:

  | Folders of | See them | Make, rename, move, delete them; move items |
  |---|---|---|
  | Workflows | `workflow:read` | `workflow:write` |
  | Forms | `form:submit` | `form:manage` |
  | Scripts | `script:read` | `script:manage` |
  | Datasets | `dataset:read` | `dataset:manage` |
  | Snippets | `snippet:read` | `snippet:manage` |

- **Deleting a folder** moves what was in it up a level. It never deletes an item.
- **The System folder** of each kind holds the items installed from Huxley's built-in packs, each pack's in a subfolder named after it (**System / ConnectWise Automate**, for example). It's made the first time a built-in pack installs something of that kind in an organization. It and its pack folders can't be renamed, moved or deleted, and you can't add folders or other items to them. Built-in items stay where they are, but can still be edited as usual.
- **Other packs:** what a pack installs goes into a top-level folder named after the pack, in each kind's tree. You can rename, move or delete it like any other folder.
- **Counts and lists include subfolders:** a folder's number counts everything below it, and choosing it lists its subfolders' items too, labelled with their folder.

## Tags

Workflows, forms, scripts, datasets and snippets can also carry **tags**: the same shared tags as organizations, managed under **Settings → Fields & tags** (anyone with `tag:manage` can make one). Tags cut across folders and organizations, and they aren't part of an item's versions, so tagging a workflow needs no draft or publish. Built-in items can be tagged too.

- Each row shows its tags. The tags used in a list appear under its folders, with how many items carry each: choose one to list just those.
- **Tag workflows** (or forms, and so on) above the list: choose items, then a tag, and **Add tag** or **Remove tag**. With `tag:manage`, **New tag…** makes one as it's applied.
- An item's own page (a form's **Edit** page) shows its tags under its name: **×** takes one off, and **Add a tag** puts one on (or, with `tag:manage`, a **New tag…**).
- Seeing and changing an item's tags takes the same permissions as its folders (the table above).
- In files, tags travel by name: [Git sync](git-sync.md#what-s-written) and `huxley sync pull` write them as `tags` (a workflow's as `metadata.tags`), and `huxley sync push` and `huxley workflows push` set them from the files.

## API

| | |
|---|---|
| `GET /api/v1/folders?kind=form` | Folders of a kind (`workflow`, `form`, `script`, `dataset` or `snippet`), with how many items each holds directly |
| `POST /api/v1/folders` | `{ "kind": "form", "orgId": ..., "folder": { "name": "HR", "parentId": null } }` |
| `PATCH /api/v1/folders/{id}` | `{ "name": ..., "parentId": ... }`: rename or move |
| `DELETE /api/v1/folders/{id}` | Delete; what was in it moves up |
| `POST /api/v1/folders/move` | `{ "kind": "form", "itemIds": [...], "folderId": ... }` (`null`: unfiled), 1 to 500 items |
| `GET /api/v1/folders/tags?kind=form` | `[{ "itemId", "tagId" }]` for every item of the kind you can see (the tags themselves: `GET /api/v1/tags`) |
| `POST /api/v1/folders/tags` | `{ "kind": "form", "itemIds": [...], "tagId": ..., "remove": false }`, 1 to 500 items |
| `PUT /api/v1/folders/tags/{kind}/{id}` | `{ "names": [...] }`: the item's tags become exactly these, by name. New names become tags with `tag:manage`, and are refused (422) without it |

One item's tags are also at `/api/v1/entities/{kind}/{id}/tags` (`GET`, and `PUT`/`DELETE` `.../tags/{tagId}`), as for organizations.

Each workflow, form, script, dataset and snippet has `folderId` and `system` (installed from a built-in pack).
