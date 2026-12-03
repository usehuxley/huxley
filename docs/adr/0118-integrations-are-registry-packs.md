# ADR-118: Integrations are registry packs, not built into the binary

- **Status:** Accepted (owner's decision)
- **Date:** 2026-12-02
- **Amends:** ADR-028

## Context

Six integration packs shipped inside the binary as built-in packs: Microsoft Graph, Slack, ConnectWise Automate, ImmyBot, QuickBooks Online and Xero. The Integrations page offered the first two from a built-in catalog. Every change to a spec or overlay needed a Huxley release, the binary carried content most installs never use, and integrations were the one kind of pack that didn't come from the registry like everything else third parties write.

## Decision

- **No integration ships inside the binary.** The six packs leave the built-in list. Built-in packs are now only the system workflows, templates and standards that go with Huxley's own modules.
- **Huxley publishes them to the community registry** (packs.usehuxley.io), signed with its publisher key. Their source moves to `packs/` at the root of the monorepo, so the engine tests that run their workflows and specs stay next to them and run in Huxley's CI. The registry repository (`usehuxley/huxley-packs`) builds and publishes them from the Huxley commit in its `.huxley-rev`, alongside its own packs.
- **The built-in integration catalog goes away**, with its API (`/api/v1/integrations/catalog`). The Integrations page lists the packs in configured registries whose newest version adds an integration, and **Review** opens the normal pack review.
- **Registries stay opt-in.** No registry is configured by default. Without one, integrations are installed by uploading their `.hxpack`, which also covers instances with no internet access.
- **Pack versions carry on.** The packs keep their versions, so instances that installed them as built-ins see later registry versions as upgrades.

## Consequences

- Integration fixes and new actions ship when the registry publishes them, not with a Huxley release.
- Features built on an integration (mailbox polling and calendar sync on Microsoft Graph, accounting sync on QuickBooks Online or Xero) need its pack installed first, from a registry or an upload. The setup wizard and docs point there.
- An instance without a registry has one more step for integrations: downloading the pack from the registry's site and uploading it.
- Publishing a change to one of these packs needs `.huxley-rev` in the registry repository moved to a Huxley commit that has it.
