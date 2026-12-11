# Search

Press `Ctrl+K` (`⌘K` on a Mac), or click **Search or jump to…** in the top bar, to open the command palette. Start typing to find things, or to run a command such as *Go to Workflows*.

## What it finds

Type at least two characters. Huxley shows the best five matches of each kind, close matches included, so a typo still finds it:

| Kind | Matched on | Shown when |
|---|---|---|
| Tickets | Title, or reference (`T-1042` or `1042`) | The service desk is on and you can read tickets |
| Clients | Name | Clients and contacts is on and you can read them |
| Contacts | Name and email | The same |
| Workflows | Name and key | You can read workflows |
| People | Name and email | You can see people (Workforce) or users |

Search only finds what you're allowed to see: tickets, clients, contacts and workflows in the organizations where you hold the permission. Open tickets rank before resolved ones, and a ticket whose number you typed comes first.

To find tickets by what they're about rather than their words, use [Tickets → By meaning](servicedesk.md#search-by-meaning).

## Keyboard shortcuts

Press `?` anywhere (outside a text field), or pick **Keyboard Shortcuts** in your account menu, for the list. Apart from `Ctrl+K` and `Ctrl+S`, none of them apply while you're typing in a field.

| Keys | Does |
|---|---|
| `Alt+1` … `Alt+8` | Open that tab in the tab bar |
| `Alt+9` | Open the last tab |
| `Alt+[` / `Alt+]` | The previous / next tab |
| `Alt+Shift+←` / `Alt+Shift+→` | Move the focused tab |
| `Alt+Shift+1` … | Go to that space in the rail (Home, Business, Engine, …) |
| `Alt+↑` / `Alt+↓` | The previous / next item in the space's menu |
| `Ctrl+K` / `⌘K` | Search or jump |
| `Ctrl+S` / `⌘S` | Save the draft, in a workflow, form, script or snippet editor |

On a Mac, `Alt` is `⌥ Option`. When more tabs are open than fit, the mouse wheel scrolls the tab bar sideways.

## API

`GET /api/v1/search?q=…` returns the same results, as `{ kind, id, title, subtitle }` objects.
