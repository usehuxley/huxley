# Credential vault

The credential vault keeps each client's admin logins, API keys, Wi-Fi passwords and secret notes next to the rest of its information. Secrets are encrypted, never shown until you reveal one, and every reveal is recorded with who, when and why.

**Who this is for:** technicians who need a client's passwords, and administrators who decide who may reveal them.

**Before you start**

- The **Credential vault** module (`vault`) must be on (**Settings → Modules**). It's optional and not part of any preset.
- To see the list of items (never their secrets) you need `vault:read`. To reveal a secret you need `vault:reveal`. To add, change and delete items you need `vault:manage`. Technicians have all three; the Read-only role has `vault:read`.

## Find a password

1. Open the client (**Clients → Clients**, then the client's name).
2. Go to the **Passwords** tab.

Each item shows its name, kind (**Login**, **API key**, **Wi-Fi**, **Secret note**, **SNMP** or **Other**), username, address, notes and tags, and when it was last revealed. Click the copy icon next to a username to copy it.

<Screenshot alt="A client's Passwords tab: a list of items with name, kind badge, username with a copy icon, address and tags, 'Last revealed …' under each, and the Reveal and Add buttons" />

## Reveal a secret

1. Click **Reveal** on the item.
2. Optionally give a **Reason**, such as the ticket you're working on.
3. Click **Reveal**.

The secret shows for 30 seconds, with **Copy**, and then hides again. Your name and reason are recorded, even if the item is deleted later.

<Screenshot alt="The Reveal dialog for 'Firewall admin': the Reason field with 'T-1042 VPN outage' typed in, and the note 'The reveal is recorded with your name and the reason.'" />

## Send a password to a client

To give a client a password without putting it in an email or a ticket, click **Send** on the item. It's revealed (give a reason, as above) to your browser, which puts it, with the username, into a **New Secret Link**: a one-time link that opens in the client portal and is deleted once used. See [Secret links](secret-links.md). You need `secret_link:create` and the **Secret Links** module on, as well as `vault:reveal`.

To get a new password from a client (a changed Wi-Fi password, say), click **Request** on the item. That makes a [secret request](secret-links.md#request-a-secret): a link where the client types it in the portal, encrypted in their browser. When they answer, open the request, click **Reveal**, and then click **Save to Vault** to make what they sent the item's new secret, or, for a file, the item's file. You need `secret_link:create` and `vault:manage`.

## Files

An item can hold one file, such as a certificate, a key file or recovery codes. To add one, click **Edit** on the item (or **Add** for a new one), choose it under **File**, and click **Save**; a new file replaces the one it held. You need `vault:manage`. A file a client sends with a [secret request](secret-links.md#request-a-secret) gets there with **Save to Vault**. The item shows the file's name and size. To download it, click **File** on the item, give a reason as for a reveal, and click **Download**: it's recorded like a reveal (as a file, in the item's reveal log). To remove it, click **Edit**, tick **Remove the file**, and click **Save**. Files are at most 10 MiB, and are encrypted like secrets.

## Add a password

1. On the client's **Passwords** tab, click **Add**.
2. Fill in the **Name**, **Kind**, **Username**, **Address** (a URL, host or IP), **Secret**, **Notes** (not secret: how to use it, who owns it) and **Tags**.
3. Click **Save**.

## SNMP credentials

An item of the kind **SNMP** holds what [network discovery](discovery.md#snmp) needs to ask a device over SNMP:

- **v2c**: the **Community**.
- **v3**: the **SNMPv3 User** (in the username), the **Security Level** (authentication and privacy, authentication only, or neither), the **Authentication** protocol (SHA-1, SHA-224, SHA-256, SHA-384 or SHA-512) and key, the **Privacy** protocol (AES-128, AES-192 or AES-256) and key, and an optional **Context**. Keys are at least 8 characters. MD5 and DES aren't offered.

The version, level and protocols are shown with the item. The community or keys are its secret: encrypted, and only revealed like any other. To change the protocols, edit the item and leave the keys empty to keep them; a new version or security level needs the community or keys again. A client can send a v2c community with a [secret request](secret-links.md#request-a-secret).

## Change or delete a password

1. Click **Edit** (the pencil) on the item.
2. Change the details. Leave **Secret** empty to keep the current one, type a new one to replace it, or tick **Remove the secret** to clear it.
3. Click **Save**, or **Delete** to remove the item.

## How secrets are kept safe

- **Encrypted at rest** with the organization's own data key, like connection credentials and secret variables. Each secret is bound to its item, so it can't be moved to another.
- **Never listed.** Lists, item reads, the audit log and events never include a secret or a file's contents (only the file's name and size). Only a reveal or a download returns them, and that response is marked not to be cached.
- **Audited.** Adding, changing and deleting items, and every reveal, are recorded in the audit log. The record says whether a secret was set or cleared, never what it was.
- **Per organization.** An item belongs to one organization and is seen only by people with access there.

::: tip
For a stricter setup, give technicians a custom role without `vault:reveal`, so they can see what exists but must ask someone else to reveal it.

Scripts run on Huxley Agent devices can use vault items too, without anyone seeing them: see [Give a script secrets from the vault](agents.md#give-a-script-secrets-from-the-vault). Each such run is recorded as a reveal, with the script (and, for a workflow, the workflow run) as the reason, and who ran it when a person did.
:::

## Technical details

### Permissions

| Permission | Allows |
|---|---|
| `vault:read` | Seeing items (never their secrets) and who revealed them |
| `vault:reveal` | Revealing secrets and downloading files, each one recorded |
| `vault:manage` | Adding, changing and deleting items and their secrets |

### Events

Audit events: `vault.item_created`, `vault.item_updated`, `vault.item_deleted`, `vault.secret_revealed` and `vault.file_revealed`. Each reveal also raises the `vault.secret_revealed` workflow event with the item's `name` and `kind`, the `reason` and the `actorId`, never the secret. Each file download raises `vault.file_revealed`, with the same fields and the `fileName`, never the file. Use it, for example, to notify the account manager whenever a break-glass login is revealed.

### API

| Endpoint | |
|---|---|
| `GET /api/v1/vault/items?orgId=…&q=…&kind=…` | Items you can see (never secrets) |
| `POST /api/v1/vault/items` | Add one (`orgId`, `name`, `kind`, `username`, `url`, `notes`, `tags`, `secret`). For `kind: "snmp"`, send `snmp`: `version` (`v2c` or `v3`), `securityLevel`, `authProtocol`, `privProtocol`, `context`, and the `community` or `authKey` and `privKey`; the v3 user is `username` |
| `GET`, `PATCH`, `DELETE /api/v1/vault/items/{id}` | Read (with `fileName`, `fileContentType` and `fileSize` when it holds a file), change (send the `version` you read; `secret` replaces it, `clearSecret` removes it, `clearFile` removes the file), delete |
| `POST /api/v1/vault/items/{id}/reveal` | `{ secret }`, with an optional `reason`; recorded and audited |
| `POST /api/v1/vault/items/{id}/file` | Puts a file on the item, replacing any it held (`vault:manage`): `multipart/form-data` with the file in `file`, at most 10 MiB. Audited with its name and size |
| `POST /api/v1/vault/items/{id}/file/reveal` | `{ name, contentType, data }` (base64), with an optional `reason`; recorded and audited |
| `GET /api/v1/vault/items/{id}/reveals`, `GET /api/v1/vault/reveals` | Who revealed what, newest first (deleted items included) |

See the [API reference](https://docs.usehuxley.io/api/reference/).
