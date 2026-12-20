# Search and shortcuts

One search box finds tickets, development stories, clients, contacts, workflows and people from anywhere in Huxley, and also jumps you to pages. Keyboard shortcuts let you move between spaces and tabs without the mouse.

**Who this is for:** everyone on staff.

## Search or jump

1. Press `Ctrl+K` (`⌘K` on a Mac), or click **Search or jump…** in the top bar.
2. Type at least two characters. Results appear as you type, grouped by kind.
3. Pick a result (click it, or use the arrow keys and `Enter`) to open it.

You can also type a command instead, such as **Go to Workflows**, **Go to Integrations** or **Your profile and sessions**, to jump to that page.

<Screenshot alt="The search box open over the Home page with 'acme' typed, and results grouped under Ticket, Client, Contact and Person, each with a line of detail underneath" />

## What it finds

Huxley shows up to five matches of each kind, close matches included, so a typo still finds what you meant.

| Kind | Matches | Shown when |
|---|---|---|
| **Ticket** | Title, or number (`T-1042` or `1042`) | The service desk is on and you can view tickets (`ticket:read`) |
| **Story** | Title, or number (`DEV-42` or `42`) | Development is on and you can view stories (`dev:read`) |
| **Client** | Name (active clients) | Clients and contacts is on and you can view them (`crm:read`) |
| **Contact** | Name and email | The same |
| **Workflow** | Name and key | You can view workflows |
| **Person** | Name and email | Workforce is on and you can see people, or you can see users |

Search only finds what you're allowed to see: items in the organizations where you hold the permission. Open tickets and stories come before resolved or done ones, and an exact number comes first. A person opens their Workforce profile when you can see it, otherwise their user page in Settings.

To find tickets by what they're about rather than their exact words, use [Tickets → By Meaning](servicedesk.md#search-by-meaning); for articles, [Knowledge → By Meaning](knowledge.md#search-by-meaning).

## Keyboard shortcuts

Press `?` anywhere outside a text field, or pick **Keyboard Shortcuts** from your account menu, to see the list. Apart from `Ctrl+K` and `Ctrl+S`, shortcuts don't work while you're typing in a field.

| Keys | Does |
|---|---|
| `Ctrl+K` / `⌘K` | Search or jump |
| `Alt+1` … `Alt+8` | Open that tab |
| `Alt+9` | Open the last tab |
| `Alt+[` / `Alt+]` | The previous / next tab |
| `Alt+Shift+←` / `Alt+Shift+→` | Move the focused tab left or right |
| `Alt+Shift+1` … | Go to the first, second, … space on the rail |
| `Alt+↑` / `Alt+↓` | The previous / next item in the space's menu |
| `Ctrl+S` / `⌘S` | Save the draft, in an editor |
| `?` | Show the shortcuts |

On a Mac, `Alt` is `⌥ Option`. When more tabs are open than fit, scroll the mouse wheel over the tab bar to move along it.

## Technical details

`GET /api/v1/search?q=…` returns the same results as a list of `{ kind, id, title, subtitle }`, where `kind` is `ticket`, `story`, `client`, `contact`, `workflow` or `person`. See the [API reference](https://docs.usehuxley.io/api/reference/).
