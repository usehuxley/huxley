# Huxley's integration packs

The integration packs Huxley publishes to the community registry, [packs.usehuxley.io](https://packs.usehuxley.io) (ADR-118). They aren't built into the binary: instances install them from a registry, or by uploading the `.hxpack`.

| Folder | Pack |
|---|---|
| `msgraph/` | `huxley/msgraph`: Microsoft Graph (Microsoft 365, Entra ID, Intune) |
| `slack/` | `huxley/slack`: Slack |
| `cwautomate/` | `huxley/cwautomate`: ConnectWise Automate |
| `cwmanage/` | `huxley/cwmanage`: ConnectWise Manage (ConnectWise PSA) |
| `immybot/` | `huxley/immybot`: ImmyBot |
| `quickbooks/` | `huxley/quickbooks`: QuickBooks Online accounting sync |
| `xero/` | `huxley/xero`: Xero accounting sync |
| `unifi/` | `huxley/unifi`: UniFi Network devices and clients into network discovery |
| `meraki/` | `huxley/meraki`: Cisco Meraki devices and clients into network discovery |
| `googleworkspace/` | `huxley/googleworkspace`: Google Workspace users, OAuth tokens and audit logs (read-only) for the access map |

They're here, not in the registry repository, so the engine tests that run their specs and workflows (`crates/huxley-engine/tests/`, `crates/huxley-integrations/tests/packs.rs`) change with them. [usehuxley/huxley-packs](https://github.com/usehuxley/huxley-packs) builds and publishes them from the Huxley commit in its `.huxley-rev`.

**Changing one:** a published version never changes, so bump `version` in its `pack.yaml` with any change to its files. Then move `.huxley-rev` in huxley-packs to a commit that has the change.

Build one locally with `huxley pack build packs/<name> --out <name>.hxpack`.
