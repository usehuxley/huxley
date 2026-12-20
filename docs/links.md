# Links

**Home → Links** keeps the tools and sites your team uses in one place: the RMM, the documentation platform, vendor portals, admin centres. Instead of hunting through bookmarks, everyone opens them from Huxley.

**Who this is for:** everyone on staff; administrators or team leads who keep the list.

**Before you start**

- To see links you need `link:read`. Technicians and the Read-only role have it.
- To add, change and delete links you need `link:manage`.

## Open a link

1. Go to **Home → Links**.
2. Find the link: type in **Search links** (it matches the name, description, category and address), or pick a **Category**.
3. Click the link. It opens in a new browser tab.

Switch between **Cards** (grouped by category; links without one are under **Other**) and **List** (a table). Your browser remembers which you picked.

<Screenshot alt="Home → Links in Cards view: the Search links box, the Category filter, the Cards and List switch, the Add Link button, and link cards with logos grouped under RMM, Documentation and Other" />

## Add a link

1. On **Home → Links**, click **Add Link**.
2. Fill in the **Name** and **URL** (starting `https://` or `http://`), and optionally a **Description** and **Category** (links are grouped by it).
3. Optionally add a **Logo**: a PNG, JPEG, WebP or SVG image up to 200 KB. Links without one show their first letter.
4. To show it only to some people, pick teams under **Shown To**. With none picked, everyone who can see links sees it.
5. Click **Add Link**.

To change a link, click its pencil (or **Edit** in the list), change it and click **Save**. **Delete Link** removes it.

## Who sees which links

A link belongs to your organization. Everyone with `link:read` there sees it, unless it's limited to some teams with **Shown To**: then only members of those teams see it. Teams are set up under **Settings → Teams**.

People with `link:manage` see every link they manage, whichever teams it's for, so they can look after them.

## Technical details

Logos are stored with the link as a `data:` URL. Adding, changing and deleting links is audited (`link.created`, `link.updated`, `link.deleted`).

| Endpoint | |
|---|---|
| `GET /api/v1/links` | The links meant for you, by category and then name. Needs `link:read` or `link:manage` somewhere |
| `GET /api/v1/links/{id}` | One link |
| `POST /api/v1/links` | `{ orgId, link: { name, url, description?, category?, logo?, audienceTeams? } }`. Needs `link:manage` at `orgId` |
| `PUT /api/v1/links/{id}` | Replaces it: the same fields, plus the `version` you read (`409` if someone changed it since) |
| `DELETE /api/v1/links/{id}` | Deletes it |
| `GET /api/v1/link-teams` | The teams a link can be shown to. Needs `link:manage` |

See the [API reference](https://docs.usehuxley.io/api/reference/).
