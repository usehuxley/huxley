# Links

**Home → Links** keeps the tools and sites your people use in one place: the RMM, the documentation platform, vendor portals, admin centres. Each link has a name, a web address, and optionally a description, a category and a logo.

- **Cards or a list.** Cards are grouped by category (links without one are under **Other**). The list shows the same links in a table. Your browser remembers which you picked.
- **Search and filter** by name, description, category or address, or pick one category.
- **Links open in a new tab.**

## Who sees what

A link belongs to an organization. People with `link:read` there (or above it) see it. Technicians and Read-only users have it.

To show a link to only some people, pick **Shown To** teams when you add or edit it. Then only members of those teams see it. With no teams picked, everyone who can see links there sees it. Teams are set up in **Settings → Teams**.

People with `link:manage` add, change and delete links (**Add Link**, and the pencil on each link). They see every link at the organizations where they manage links, whichever teams it's for, so they can look after them.

## Logos

A logo is a PNG, JPEG, WebP or SVG image up to 200 KB, stored with the link as a `data:` URL. Links without one show their first letter.

## The API

| | |
|---|---|
| `GET /api/v1/links` | the links meant for you, by category and then name. Needs `link:read` or `link:manage` somewhere |
| `GET /api/v1/links/{id}` | one link |
| `POST /api/v1/links` | `{ orgId, link: { name, url, description?, category?, logo?, audienceTeams? } }`. Needs `link:manage` at `orgId` |
| `PUT /api/v1/links/{id}` | replaces it: the same fields, plus the `version` you read (`409` if someone changed it since) |
| `DELETE /api/v1/links/{id}` | deletes it |
| `GET /api/v1/link-teams` | the teams a link can be shown to. Needs `link:manage` |

Addresses must start `https://` or `http://`. Adding, changing and deleting links is audited (`link.created`, `link.updated`, `link.deleted`).
