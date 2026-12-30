# The Huxley Agent

The Huxley Agent is a small program you install on your clients' Windows, macOS and Linux devices. It reports each device's hardware and software to Huxley, and it can run scripts on the device once your approvers have approved them with a passkey.

**Who this is for:** the administrators who set up the agent, and the technicians who approve devices and run scripts on them. Clients' own administrators see their devices in the [client portal](portal.md#huxley-agent).

**Before you start:**

- **The agent must be turned on for your Huxley server.** It's off by default. Whoever runs your Huxley server turns it on and starts the agent gateway: see [Turn the agent on](#turn-the-agent-on) under **Technical details**. Until then, **Engine → Endpoints** and **Settings → Huxley Agent** say **The agent is off**. It isn't a module, so there's nothing to turn on under **Settings → Modules**.
- **Permissions**, at the organization whose devices you work with:
  - To see devices and enrolment tokens: *See Huxley Agent devices and enrolment tokens* (`agent:read`). Technicians and read-only users have it.
  - To create enrolment tokens, and approve or revoke devices: *Create enrolment tokens, and approve and revoke Huxley Agent devices* (`agent:manage`).
  - To run approved scripts on devices: *Run approved scripts on Huxley Agent devices, and see their results* (`agent:run`).
  - To approve scripts with your passkey: *Approve script versions to run on Huxley Agent devices* (`agent:approve`).

  Owners and administrators have all four. Give the others through a custom role under **Settings → Roles**.

## How the agent keeps devices safe

The agent is built around one rule: **someone who takes over your Huxley server still can't run code on your clients' devices.** Each device checks everything itself before it runs anything:

- **Enrolment.** A device joins with an **enrolment token** you create. It then waits until someone approves it, unless the token approves it automatically.
- **Capability ceiling.** Each install says what the agent may ever do on that device: **Inventory only**, **Approved scripts**, or **Scripts and ad-hoc**. It's written in the device's own config file. Huxley can lower it, but never raise it.
- **Approvals.** A script runs only after enough **approvers** have approved that exact version with their passkey.
- **The signing root and policy.** Your organization keeps a **signing root** key offline, on hardware security keys, never on the Huxley server. It signs a **policy** that tells devices which approvers to trust. Devices run scripts only under a policy signed by that root.

Inventory works as soon as a device is approved. Running scripts needs the signing root and approvers too: see [Set up script running](#set-up-script-running).

The full threat model is in [Agent threat model](agent-threat-model.md).

## Create an enrolment token

An enrolment token lets devices join one organization, usually a client. You create one token per batch of installs, and get the config file the agent needs.

1. Go to **Settings → Huxley Agent** (under **Platform**). You can also click **Enrolment and Approvers** on **Engine → Endpoints**.
2. Under **Enrolment Tokens**, fill in:
   - **Organization**: the client whose devices will use it.
   - **Name**: for example "Acme laptops".
   - **Expires after (days)**: 1 to 365. The default is 7.
   - **Devices it can enrol**: how many devices may use it. The default is 10.
   - **Approve the first … devices automatically** (optional): leave it empty to approve every device yourself.
   - **Only hostnames matching** (optional): with automatic approval, only devices whose hostname matches, for example `ACME-*`.
3. Click **Create Token**.
4. Huxley shows the token **once**. Choose the **Capability ceiling for these installs**:
   - **Inventory only: no code can run on the device**
   - **Approved scripts**
   - **Approved scripts and passkey-approved ad-hoc scripts**
5. Huxley then shows the agent's config. Copy it straight away: you can't see the token again.

<Screenshot alt="Settings → Huxley Agent after clicking Create Token: the token shown once, the Capability ceiling for these installs menu set to Approved scripts, and the agent's config file below it" />

The config holds the gateway's address, the token, the ceiling and the certificate the agent uses to check it's talking to your gateway. Once your signing root is registered, it also holds the root's public key. The [config file reference](#the-config-file) lists every setting.

To stop a token being used, click **Revoke** beside it in the list. Devices already enrolled with it keep working.

::: warning
Pick the ceiling carefully. Only someone with administrator rights on the device can raise it later, by editing the config file. If the config has no ceiling, or one the agent doesn't recognise, the agent uses **Inventory only**.
:::

## Install the agent on a device

The agent comes as a package for each platform: an `.msi` for Windows, a `.pkg` for macOS (Intel and Apple silicon), and `.deb` and `.rpm` packages for 64-bit Intel/AMD Linux with systemd. They're built by the project's **Agent packages** workflow. They aren't signed or published yet; that follows once the project's signing keys exist.

Deploy the package and the config file through your own tools: your RMM, Intune, Group Policy or MDM. Don't fetch the config from Huxley onto the device. Delivering it yourself means a compromised server can't give a device the wrong settings.

The config file goes here:

| Platform | Config file |
|---|---|
| Windows | `C:\ProgramData\Huxley\Agent\huxley-agent.toml` |
| macOS | `/Library/Application Support/Huxley Agent/agent.toml` |
| Linux | `/etc/huxley-agent/agent.toml` |

### Windows

1. Copy the config to `C:\ProgramData\Huxley\Agent\huxley-agent.toml`.
2. Install the `.msi` silently, for example `msiexec /i huxley-agent.msi /qn`.

You can do these in either order: the agent waits until the config arrives. Without the MSI, `packaging\windows\install.ps1 -Binary .\huxley-agent.exe -Config .\huxley-agent.toml` (as Administrator) does the same.

To let this device scan its network for Huxley, add `DISCOVERY_ALLOW=192.168.10.0/24,10.20.0.0/16` (and optionally `DISCOVERY_EXCLUDE=…`) to the `msiexec` command, or `-DiscoveryAllow` to `install.ps1`. See [Network discovery from a device](#network-discovery-from-a-device).

### macOS

1. Install the `.pkg`, for example `sudo installer -pkg huxley-agent.pkg -target /`.
2. Put the config at `/Library/Application Support/Huxley Agent/agent.toml`, for example from your MDM.

Either order works: the agent waits for the config. Some inventory needs privacy permissions that an MDM configuration profile (PPPC) can grant ahead of time. Without them, the agent reports less.

### Linux

1. Put the config at `/etc/huxley-agent/agent.toml` (readable by root, writable only by root).
2. Install the package: `sudo apt install ./huxley-agent_*_amd64.deb` or `sudo dnf install ./huxley-agent-*.rpm`.

If you install the package first, start the agent once the config is in place:

```sh
sudo systemctl start huxley-agent-core huxley-agent-net huxley-agent-exec
```

To let this device scan its network for Huxley, install with `HUXLEY_AGENT_DISCOVERY_ALLOW="192.168.10.0/24"` in the environment (`sudo HUXLEY_AGENT_DISCOVERY_ALLOW=… apt install …`), or run `sudo huxley-agent setup --discovery-allow=192.168.10.0/24` afterwards. See [Network discovery from a device](#network-discovery-from-a-device).

### Check the install

On the device, as an administrator, run `huxley-agent status` (on Windows, `"C:\Program Files\Huxley Agent\huxley-agent.exe" status`). It shows whether the device has enrolled, its organization, when its certificate expires, its ceiling, whether its key is in the TPM, and the fingerprints of the pinned certificate and signing root. Compare those fingerprints with the ones in Huxley, through a channel you trust.

## Approve a new device

A new device appears on **Engine → Endpoints** with the status **Waiting for approval**, unless its token approved it. A device is **Quarantined** instead when its key, its hardware or its TPM matches a device already enrolled in the same organization. That usually means a cloned virtual machine or a re-imaged computer. The reason says which one matched. The TPM check uses the TPM's endorsement key, which is different on every TPM: Linux and Windows devices with a TPM send it, and devices without one (and Macs, whose Secure Enclave has no endorsement key) are compared on their key and hardware only.

1. Go to **Engine → Endpoints**. A banner says how many devices are waiting for a decision. Click **Show** to list them.
2. Click the device's name.
3. Check the hostname, organization, operating system and serial number. For a quarantined device, read the reason under the title.
4. Click **Approve**.

The device gets its certificate the next time it calls in, usually within a minute, and starts sending its inventory.

<Video title="Enrolling and approving a first device" summary="60–90s: create an enrolment token in Settings → Huxley Agent, choose a ceiling and copy the config, install the agent on a Windows device, then approve it on Engine → Endpoints and see its inventory arrive" />

## Find and check devices

**Engine → Endpoints** lists every device you can see, with its organization, status, agent version, what it **Can run** and when it was **Last seen**.

- Search by hostname, serial number, OS version, agent version or organization.
- Filter by **Status**, **OS** and **Organization**. **Clear Filters** removes them.

<Screenshot alt="Engine → Endpoints: the banner saying 2 devices are waiting for a decision, the search box with the Status, OS and Organization filters, and the device list with Device, Organization, Status, Agent, Can run and Last seen columns" />

Click a device to open its page:

- **Inventory**: the system, OS, processor, memory, uptime, disks (and whether each is encrypted), network adapters, local administrators and installed software, with a search box.
- **Recent Tasks**: the scripts sent to it, with their status, exit code and output.
- **Device**: organization, operating system, agent version, what it can run, last seen, and when it was enrolled and approved, and its certificate expires.
- **Connection**: the signature suites it supports and the fingerprint of its key for sealed secrets.
- **Asset**: a link to the device's asset in [Assets](assets.md), when it has one.

<Screenshot alt="A device's page under Engine → Endpoints: the hostname with its Active status, the Inventory section with disks marked Encrypted, Recent tasks, and the Device and Connection panels on the right" />

## Revoke a device

Revoke a device that's been retired, lost or stolen. It's cut off on its next call and can't connect again.

1. Open the device from **Engine → Endpoints**.
2. Click **Revoke**.
3. Optionally give a reason under **Why (optional)**. It's kept with the device and in the audit log.
4. Click **Revoke**.

To bring a device back, enrol it again with a new token.

## Inventory

An approved device sends its inventory: the agent checks every 15 minutes and sends it when something changed, and at least once a day. Collecting it only reads from the device; nothing runs on the server's behalf.

Each changed inventory also updates the device's asset in [Assets](assets.md), as a source called `huxley_agent`. The built-in **Agent inventory** pack does this: its workflow, *Keep agent devices' assets up to date*, runs `core.agent.sync_inventory` on `agent.inventory_changed`. Huxley installs it when **Assets and CMDB** is turned on. Switch its trigger off to stop it, or change its step, for example to not make assets for new devices. Huxley matches the device to an existing asset by its agent ID, then its serial number, then its hostname, within the device's organization. So a device already synced from your RMM is updated, not duplicated. Values someone changed by hand are kept. A device that matches nothing becomes a new **Server** or **Workstation** asset. The [asset sync rules](assets.md#syncing-from-datasets) explain the matching in full.

What each platform reports:

| | Windows | macOS | Linux |
|---|---|---|---|
| Hardware | Manufacturer, model, BIOS serial, processor, memory, virtual machine | Model, serial, processor, memory, virtual machine | Manufacturer, model, serial, processor, cores, memory, virtual machine |
| Operating system | Name and edition (a Server edition makes a Server asset) | Name and version | Name, version, kernel, architecture |
| Disks | Fixed disks, with BitLocker status | Disks, with FileVault on the system volume | Mounts, with whether LUKS encrypts them |
| Network | Adapters with MAC and IP addresses | Interfaces | Interfaces with MAC and IP addresses |
| Software | Installed programs | Applications in `/Applications` | Installed packages (dpkg or rpm) |
| Administrators | Local Administrators group | The admin group | The `sudo`, `wheel` and `admin` groups |
| Other | Last signed-in user, uptime, Windows Update restart pending | Uptime | Uptime, restart pending |

## Set up script running

Before any device runs a script, you need a signing root, at least one approver, and a signed policy that lists them. You do this once per provider organization. It takes someone comfortable with a command line; the commands are in [The signing root and policy](#the-signing-root-and-policy).

1. **Make the signing root** offline with `huxley-root init`, on at least two hardware security keys, and register its public key under **Settings → Huxley Agent → Signing Root and Policy**.
2. **Install devices with the root pinned.** Tokens created after you register the root include it in the config (`root_key`). Devices installed before then need the new config.
3. **Enrol approvers** (below).
4. **Sign the policy** with `huxley-root sign` and upload it on the same card.

Each time the approvers or rules change, Huxley prepares a new draft policy. Devices follow only once the root holder signs it and uploads it.

## Enrol as an approver

Approvers approve script versions. Each approval is signed twice: by your passkey, and by a post-quantum key that your passkey unlocks. You need the `agent:approve` permission at the provider organization, and a passkey that supports the **PRF** extension. Passkeys in password managers, iCloud Keychain, Google Password Manager and Windows Hello do, and so do recent security keys.

1. Go to **Settings → Huxley Agent**.
2. Under **Approvers** for your organization, type a name under **Enrol yourself as an approver**, for example the device your passkey is on.
3. Click **Enrol with My Passkey** and follow your browser's prompt.

Your name appears with **Waiting for the next signed policy**. Once the root holder signs and uploads the next policy, it changes to **In the policy**, and your approvals count. Enrolling again replaces your previous approver key.

To remove an approver, click **Revoke** beside them. You can revoke your own; revoking someone else's needs `agent:manage`.

If you'll approve from the command line, enrol with a passkey on a **hardware security key** (a YubiKey or similar). A passkey on a phone or in a password manager can't be reached from the CLI.

## Approve a script version

Scripts are written and published in **Engine → Scripts**. A published version needs approvals before devices will run it.

1. Open the script in **Engine → Scripts**.
2. In the side panel, find **Agent approvals**. It shows who has approved this version, how many approvals the policy needs, and the SHA-384 of the source.
3. Click **Approve Version N** and touch your passkey.

Your passkey signs this exact source, its parameters, the names of its secrets and the vault items they're limited to, the script and the account it runs as. If the version asks for secrets, the panel lists their names, and the vault items each one is limited to. If you wrote the version and the policy doesn't let authors approve their own, someone else approves it. If the policy needs this script approved from the command line, the panel shows the `huxley agent approve` command instead: see [Approve from the command line](#approve-from-the-command-line).

<Screenshot alt="A published script in Engine → Scripts, its side panel showing Agent approvals with 1 of 2, one approver listed, the source hash, the Approve Version 3 button, and Run on devices below" />

## Run a script on devices

You need `agent:run` at each device's organization.

1. Open the approved script in **Engine → Scripts**.
2. Under **Run on devices**, tick the devices. Only active devices whose ceiling allows scripts are listed.
3. Fill in the script's parameters, and the **Timeout (seconds)** (the default is 300).
4. If the script asks for secrets, choose a vault item for each one under **Secrets**. See [Give a script secrets from the vault](#give-a-script-secrets-from-the-vault).
5. Click **Run on N Devices**.

Each device checks the approvals, the policy and the parameters itself before it runs anything. Devices pick the task up the next time they call in, about once a minute. An offline device runs it when it's back, unless the task has expired first. The results appear under **Run on devices**, and on each device's page under **Recent Tasks**.

A run on more than 25 devices, on several clients, or that takes you past 100 devices in 15 minutes asks for your passkey over exactly that run. No run goes to more than 1,000 devices.

<Video title="Approving and running a script on devices" summary="45–60s: open a published script, approve the version with a passkey, tick three devices under Run on devices, run it, then open one device's Recent tasks to see the output" />

## Give a script secrets from the vault

Some scripts need a password or an API key: a domain admin login, a backup service's token. Don't put it in the source or the parameters. Instead, the script asks for a **secret** by name, and each run fills it from the [credential vault](vault.md).

**Declare the secrets** (needs `script:manage`):

1. Open the script in **Engine → Scripts** and click the **Secrets** tab.
2. Click **Add Secret**. Give it a **Name** (lowercase letters, digits and underscores, starting with a letter, such as `admin_password`) and a **Description** that says what to fill it with. A script can ask for up to 8.
3. Save the draft and publish it.

The names are part of what approvers sign, so a version that adds or renames a secret needs approving again. Versions without secrets keep their approvals.

**Limit a secret to some vault items** (optional). By default a run can fill a secret from any vault item the person running it may reveal. To allow only certain items, under **Allowed items** for that secret, choose them from **Allow a vault item…**. The list shows the items with a secret that you can see, with their organization. A secret can allow up to 20 items. Click **×** on an item to take it off the list. With no items listed, any item the run may use is allowed. Saving checks the list: each item must still exist and hold a secret, and any item you add must be one you can see. Otherwise **Save Draft** says which secret and item to fix (an item someone else added stays as long as it exists).

The allowed items are part of what approvers sign too: adding, changing or removing them makes a new version that needs approving again. The approvals panel lists them under the secrets, and **Run on devices** and the workflow step only offer them. Huxley refuses a run that fills the secret from another item, and each device checks it again before it runs anything.

Use this when a script works on one system and should only ever get that system's credential. For a provider-wide script that should use each client's own credential, bind the secret per client instead (below).

Vault item IDs only mean something in this Huxley. [Packs](packs.md) and [Git sync](git-sync.md) carry a script's secrets without their allowed items. Installing a pack, or syncing a script back in, keeps the allowed items this Huxley already has for secrets with the same name. A new script arrives with no limits. Whether a secret is bound per client does travel with the script.

### Bind a secret per client

A provider-wide script, such as one that resets a local admin password on every client's devices, should use each client's own credential. Listing every client's item would mean a new version, and new approvals, whenever you add a client. A **binding** avoids that: it says which vault item fills a secret on one organization's devices, and approvers sign it on its own, apart from the version.

1. On the script's **Secrets** tab, tick **Bind per client** for the secret. Save and publish: binding is part of what approvers sign, so the version needs approving again.
2. Once it's approved, the script's side panel shows **Secret bindings**. Choose the organization and one of its vault items (or one of your own), and click **Bind Item**. You need `agent:approve` for that organization and `vault:read` where the item is.
3. Approvers approve the binding with their passkey, as they approve versions. It needs as many approvals as a version: your quorum, from your approvers or the client's own, plus the client's co-approvals if they require them. Then it's **Active**.

A client's own approvers can bind and approve too, in the portal (see [What clients see and control](#what-clients-see-and-control)), but only for their own devices and their own vault items.

When you run the script, you don't choose an item for a bound secret: each device gets the item its client's binding names. A device whose client has no active binding stops the whole run before anything is sent, and the error names it. If the secret also has **Allowed items**, a run can fill it from one of them for clients without a binding; a binding then takes precedence for its client.

Each organization has at most one active binding per secret. Binding a new item and getting it approved replaces the old one (shown as **Replaced**). **Revoke** stops it at once: Huxley stops using it for new runs and expires queued runs that carry it. The next signed policy lists its approvals as revoked, so devices refuse it too. You need `agent:approve` or `agent:manage` to revoke one.

**Settings → Huxley Agent → Secret Bindings** lists the bindings for an organization and its clients, across scripts. The audit log records `agent.secret_binding_created`, `_approved`, `_activated` and `_revoked`, and each run's `agent.task_created` names the binding behind each secret.

**Fill them when you run it.** Under **Run on devices**, **Secrets** lists each one with a choice of vault items. You need `vault:reveal` where each item is, and each item must belong to the device's own client or to your organization (the provider). On a run across several clients, only the provider's items fit every device. The run is refused before anything is sent if any of this doesn't hold.

**What happens to the values:**

- Huxley reveals each item once for the run. The vault records the reveal, with you as who revealed it and the script as the reason.
- Each device gets the values encrypted to its own `x25519+ml-kem-1024` key. Neither the queue nor the gateway can read them, and Huxley never stores them unencrypted or logs them.
- The audit record of the run (`agent.task_created`) names the vault item for each secret, never its value.
- When the version limits a secret to some vault items, the task also names the item that filled each secret. The device checks it against the approved list before it accepts the task. Another item is refused, the task is marked **rejected**, and nothing runs. The device's log gives the secret's name, never its value.
- On the device, the core opens them and checks every name against the approved version. A secret the approvers didn't see is refused, the task is marked **rejected**, and nothing runs. The script reads them from the file in `HUXLEY_SECRETS` (see [What a script sees](#what-a-script-sees)), and their values are replaced with `[secret]` in its output.

Ad-hoc runs never carry secrets: put the script in the library and declare its secrets instead.

## Run a one-off (ad-hoc) script

An ad-hoc script isn't in the script library. It's approved for one run only: those approving it see and sign the exact source, parameters and devices. Ad-hoc scripts are off until you turn them on:

1. **Turn them on.** In **Settings → Huxley Agent**, under your organization's approvers, tick **Allow ad-hoc scripts, approved with a passkey per run** and click **Save for the Next Policy**. The root holder then signs and uploads the new policy.
2. **Install devices that allow them**, with the ceiling **Approved scripts and passkey-approved ad-hoc scripts**. A client can still turn them off in the portal.

To write a run (needs `agent:run`):

1. Go to **Settings → Huxley Agent** and click **Ad-Hoc Scripts**.
2. Under **New Run**, choose the **Organization**, then fill in **Title**, **Language** (**PowerShell 7** or **Python 3**), **Script** and **Parameters (JSON object)**.
3. Tick the **Devices**.
4. Set **Timeout (seconds)** and **Approve within (minutes)** (at most 24 hours).
5. Click **Ask for Approval**.

To approve it (needs `agent:approve`), open the run from **Recent Runs**. **What Approvers Sign** shows the script, parameters and devices. Click **Approve This Run** and touch your passkey. Once it has enough approvals, including the client's own if it asks for them, it goes to the devices, and **Results** shows what each one reported. **Cancel the Run** stops a run that's still waiting.

Each device runs an approved ad-hoc run once, and only before it expires.

## Let a workflow run scripts: standing approvals

A workflow that uses the **Run a script on devices** step (`core.agent.run_script`) has nobody present to touch a passkey. For runs past the passkey limits above, give it a **standing approval** ahead of time:

1. Open the workflow in **Engine → Workflows**. The **Agent Standing Approvals** section appears beside the triggers once the workflow has the step, if you have `agent:run`.
2. Under **Agent Standing Approvals**, set the most **Devices** and **Clients** it may reach, and for how many **Days** (up to 365; the default is 90).
3. Click **Approve with My Passkey**.

The approval covers that workflow version only. Publishing a new version leaves it behind as **Older version**. **Revoke** ends one early.

## Require approvals from the command line

A compromised server controls the web page you approve in. For your most sensitive scripts, you can require approvals made with the `huxley agent approve` command, which checks what it's approving for itself.

1. In **Settings → Huxley Agent**, under your organization's approvers, tick the scripts under **Scripts that need approvals from the CLI**, and **Ad-hoc runs need approvals from the CLI** if you want that too.
2. Click **Save for the Next Policy**, then have the root holder sign and upload the policy.

From then on, the web app shows the command to run instead of the approve button. A client's own approvers approve in the portal, so these rules don't apply to them.

### Approve from the command line

You need an API token (from your profile, under **API Tokens**) and your approver passkey on a hardware security key.

```sh
export HUXLEY_SERVER=https://huxley.example.com HUXLEY_TOKEN=…
huxley agent approve script <script id> --version 3
huxley agent approve adhoc <run id>
huxley agent approve binding <binding id>
```

The command fetches the statement, source and parameter schema (or, for an ad-hoc run, the parameters and devices) and checks their hashes itself. It prints everything and asks you to type `approve`. For a script whose secrets are limited to some vault items, it lists each secret's allowed items by ID, with the item's name and organization when your token can see it. For a binding, it prints the script, secret, organization and vault item the binding names, and checks them against the signed statement. Then it asks for your security key's PIN and a touch. The API token only carries the approval: without your security key, it can't make one.

The `huxley` command needs to be built with security-key support (`cargo build -p huxley-server --features fido2`, which needs hidapi). The server's container image leaves it out.

## Proxies

The agent reaches the gateway through an HTTP proxy that accepts `CONNECT` (most do, for HTTPS). It works the proxy out in this order, after any [relays](#devices-without-internet-access-relays) and before connecting directly:

1. **The proxy in the config file**, with a username and password if the proxy asks for one (HTTP Basic):

   ```toml
   proxy = "proxy.corp.example:3128"
   proxy_username = "huxley-agent"   # optional
   proxy_password = "…"              # optional
   ```

   The password goes only to this proxy, never to one the agent finds by itself. Keep the config file readable by administrators only (`chmod 600` on Linux and macOS): the core warns at start if anyone can read a config with a password in it.
2. **`HTTPS_PROXY`** (or `https_proxy`, then `ALL_PROXY`) in the network process's environment, unless `NO_PROXY` covers the gateway. It may carry its own credentials: `http://user:password@proxy:3128`. On Linux the network service reads `/etc/environment` and `/etc/huxley-agent/environment`; elsewhere set it on the service (`launchctl setenv` doesn't reach daemons: add `EnvironmentVariables` to `com.usehuxley.agent.net.plist`, or on Windows the service's `Environment` registry value).
3. **The operating system's proxy settings:**
   - **Windows:** WinHTTP's proxy (`netsh winhttp set proxy`) and the Internet Settings proxy WinHTTP sees for the service, including a proxy auto-config (PAC) script, which WinHTTP fetches and runs itself. Add `proxy_pac = "http://wpad.corp.example/wpad.dat"` to name a PAC file, or `proxy_auto_detect = true` to look for one with WPAD (off by default: anyone on the network can answer a WPAD lookup).
   - **macOS:** a proxy auto-config (PAC) file, if `proxy_pac` names one or the system's **Automatic Proxy Configuration** is on; otherwise the system's **Secure Web Proxy (HTTPS)** and its bypass list, as `scutil --proxy` shows them. The agent fetches the PAC file straight from its server (no proxy, `http` or `https` only, no credentials, at most 1 MiB and 10 seconds) and has macOS's own PAC engine (CFNetwork) evaluate it, in a short-lived child process that's stopped after 15 seconds. Of the proxies the file gives, the agent uses the HTTP ones up to the first `DIRECT`, skipping SOCKS. If the file can't be fetched or evaluated, the agent logs why and falls back to the Secure Web Proxy. **Auto Proxy Discovery** (WPAD) isn't supported: set `proxy_pac` or `proxy` instead.
   - **Linux:** there's no system-wide setting beyond the environment, so only step 2. PAC files aren't supported (the agent would need a JavaScript engine to run them): set `proxy` to the proxy your PAC file names for the gateway. A `proxy_pac` in the config is ignored there, and the core's log and `huxley-agent status` say so.

Turn steps 2 and 3 off with `system_proxy = false`. `huxley-agent status` lists the proxies it would try.

#### Proxies that want Kerberos or NTLM

When the configured `proxy` answers with `Negotiate` (Kerberos) or `NTLM`, the agent authenticates as the machine:

- **Windows:** through Windows' own security support (SSPI), as the network service. On a domain-joined machine that's the computer account (`DOMAIN\COMPUTER$`), so allow the computer accounts (or a group of them) through the proxy. With `proxy_username` and `proxy_password` in the config, it uses that account instead (`DOMAIN\user` or `user@domain`). Negotiate tries Kerberos first, then NTLM.
- **Linux and macOS:** through the system's GSSAPI library (MIT Kerberos or Heimdal on Linux, the GSS framework on macOS), loaded when needed: the agent starts without it. It uses GSSAPI's default credentials, so give the network service a Kerberos identity. Name the proxy in `proxy` by the host name in its service principal (`HTTP/<name>`), usually its full DNS name: MIT Kerberos may change a short name before it asks for a ticket. On Linux, add a keytab for a principal the proxy accepts to `/etc/huxley-agent/environment` (`KRB5_CLIENT_KTNAME=/etc/huxley-agent/proxy.keytab`, readable by the `huxley-agent` user, and `KRB5CCNAME=MEMORY:huxley`); on macOS, set the same variables in `com.usehuxley.agent.net.plist`. For NTLM, set `proxy_username` (`DOMAIN\user`, or `user@domain`) and `proxy_password`: the agent answers NTLM challenges as that account itself, with no library needed. Without a username, NTLM works only with a GSSAPI NTLM module (`gss-ntlmssp` on Linux, with its `NTLM_USER_FILE`).

  With `proxy_username` and `proxy_password`, a proxy that offers only Negotiate gets Kerberos as that account too, with no keytab: the agent gets a ticket from the KDC with the password and keeps it in its own memory, never in a credential cache on disk. This needs MIT Kerberos (Heimdal and macOS's GSS framework may work, but aren't tested), and a `krb5.conf` that names the realm's KDCs, or DNS that finds them. Write the username as `user@corp.example.com` (the realm is the part after `@`, in capitals) or `user` for `krb5.conf`'s `default_realm`; with `CORP\user`, the agent uses `user` in the default realm, since `CORP` is a NetBIOS name, not a realm. The ticket is kept until a few minutes before it expires. A failure (a wrong password, or no KDC) is retried at most once a minute, so the agent can't lock the account out quickly.

  When the proxy offers both Negotiate and NTLM, the agent tries Kerberos as that account first, where GSSAPI can take a password (sc-335): Kerberos is the stronger protocol, and many domains are turning NTLM off. If it can't get a ticket (no `krb5.conf` or realm, an unreachable KDC, or a wrong password), it answers with NTLM instead, on the same connection; the proxy never sees the failed Kerberos attempt. The failure is kept for a minute, so the agent doesn't ask the KDC again on every connection meanwhile. A proxy that takes the Kerberos token but then answers it with another `407` doesn't get NTLM, on that connection or a new one (sc-360). This is deliberate: anyone who can make the proxy, or something in front of it, answer `407` could otherwise push the agent from Kerberos down to NTLM, whose responses can be cracked offline or relayed to another server. Fix Kerberos instead; the agent's log says why it failed and what to check, never the tokens:

  - **The service principal.** The ticket is for `HTTP/<proxy host>`, the host as written in `proxy`. The proxy's service account must have that principal (`setspn -L <account>` on a domain controller), so write `proxy` with the name it has, usually the full DNS name, not an alias or an IP address.
  - **The clock.** Kerberos refuses tickets from a device whose clock is more than 5 minutes from the domain controllers'. Check the device's time sync (`timedatectl` on Linux).
  - **The account.** The proxy may take the ticket and still refuse the account (it isn't in the group allowed through).

  When the proxy's reply says why (for example clock skew), the log includes that too. Where GSSAPI can't take a password (no MIT Kerberos), NTLM comes first, since Negotiate there would use the device's own credentials, not the configured account.

With a username and password in the config, the agent sends Basic first, and switches to Negotiate or NTLM if the proxy refuses it and offers one. Only the proxy named in `proxy` gets Kerberos or NTLM, never a proxy from `HTTPS_PROXY`, the OS settings or WPAD (an NTLM exchange with a proxy someone else planted could be passed on to another server as this machine). Set `proxy_negotiate = false` to send only Basic.

Whatever proxy is used, the agent's TLS runs end to end with the gateway inside the tunnel and checks the CA pinned at install, so a wrong or hostile proxy can only stop the connection, not read or change it.

## Devices without internet access: relays

A device that can't reach the internet can reach the gateway through a **relay**: another device with the agent, on the same network, that can. The relay passes the connection on without opening it: the device's encrypted connection runs all the way to the gateway, so the relay can't read or change anything, and can't run anything on the device. A relay forwards only to your gateway, never anywhere else.

Everything works through a relay: enrolment, approval, inventory, scripts and updates.

### Make a device a relay

Pick a device that's always on and can reach the gateway, enrol it like any other, and add a `[relay]` section to its config file (it must be the last section):

```toml
[relay]
listen = "0.0.0.0:8445"           # the address and port other devices connect to
# max_connections = 512           # tunnels open at once
# max_per_source = 16             # tunnels open at once from one address
# idle_timeout_secs = 300         # closes a tunnel with no traffic for this long
# allow = ["10.20.0.0/16"]        # only these networks may connect (default: any)
```

Restart the agent. The relay service (`huxley-agent-relay`, `com.usehuxley.agent.relay` or `HuxleyAgentRelay`) then listens on that port: it's installed on every device and does nothing until the config has a `[relay]` section. Let the other devices in through the device's firewall on that port:

- **Windows:** install with `msiexec /i huxley-agent.msi RELAY_PORT=8445` (or `install.ps1 -RelayPort 8445`). The installer adds an inbound Windows Firewall rule, **Huxley agent relay (in)**, for that TCP port and the relay service only. An upgrade without `RELAY_PORT` keeps the rule, and uninstalling removes it. By hand: `New-NetFirewallRule -DisplayName "Huxley agent relay (in)" -Direction Inbound -Service HuxleyAgentRelay -Protocol TCP -LocalPort 8445 -Action Allow`.
- **Linux:** if `agent.toml` already has a `[relay]` section when the package installs, the install prints the port and the `firewall-cmd` or `ufw` command that opens it. Install with `HUXLEY_AGENT_RELAY_FIREWALL=1` (e.g. `sudo HUXLEY_AGENT_RELAY_FIREWALL=1 apt install ./huxley-agent.deb`) and the package opens it itself in `firewalld` or `ufw`, whichever is running. Removing the package doesn't close it. With `nftables` or `iptables` rules of your own, open it there.
- **macOS:** the installer has an optional choice, **Let Relay Connections Through the Firewall** (off unless you pick it under **Customize**). It allows incoming connections to `huxley-agent` in the application firewall, which works per program, not per port. Of the agent's daemons, only the relay listens. Unattended: `sudo installer -pkg huxley-agent.pkg -target / -applyChoiceChangesXML relay-firewall-choice.xml`, with the file from `packaging/macos/` in the repository. Until the agent is signed with a Developer ID, pick the choice again when you upgrade, because the firewall may treat the new binary as a new program.

The relay reaches the gateway the way the device itself does: through the device's [proxies](#proxies) (the configured `proxy`, then any system proxy), then directly unless `direct = false`. It never goes through another relay, so `relays` in a relay's own config apply only to the device's own connection. It answers the configured `proxy`'s [Kerberos and NTLM](#proxies-that-want-kerberos-or-ntlm) challenges too. With `proxy_username` and `proxy_password` it uses that account. Without them it uses its own: on Windows the relay service, which is the computer account on a domain. On Linux and macOS it uses the `huxley-agent-relay` user's Kerberos identity, so give that user its own keytab. On Linux, run `systemctl edit huxley-agent-relay` and add `Environment=KRB5_CLIENT_KTNAME=/etc/huxley-agent/relay.keytab` and `Environment=KRB5CCNAME=MEMORY:relay`. On macOS, set the same variables in the relay's launchd plist. The relay process holds those credentials, so use a proxy account that can do nothing else.

The relay starts forwarding once the device is approved. Only the device's own config can make it a relay: Huxley can't turn a device into one.

### Point devices at a relay

In each device's config file, list the relays with the other top-level keys (above any `[relay]` section):

```toml
relays = ["10.20.0.5:8445", "10.20.0.6:8445"]
direct = false   # optional: never try the gateway directly
```

The device tries each relay in turn, then the `proxy` if there is one, then any [system proxy](#proxies), then the gateway directly unless `direct = false`. Each try gets 10 seconds. Leave `direct` on for laptops that move between networks.

When you create an enrolment token under **Settings → Huxley Agent**, fill in **Relays (optional)** and the install config it shows includes the `relays` line.

### Push a relay list from Huxley

To point a client's devices at a relay without editing each config file, set a **relay list** for that client under **Settings → Huxley Agent → Relay Lists** (with `agent:manage`): pick the organization and enter the relays as `host:port`, in order (up to 16). Each device in that organization gets the list in its next check-in, within a minute, and keeps it, so it still has the list after a restart while the gateway is out of reach. **Remove** takes it away at the next check-in. Both are in the audit log (`agent.relay_list_set`, `agent.relay_list_removed`).

How it combines with the device's own config:

- The relays in the device's config file come first, then the pushed ones it doesn't list already, then the `proxy`, then direct (unless `direct = false`).
- A device whose config says `pushed_relays = false` ignores the list.
- A device that's a relay itself gets no list: it reaches the gateway on its own.
- A pushed list only changes the order a device tries connections in. Whatever relay carries it, the device still checks the gateway's certificate against its pinned CA, so a wrong list can stop a device connecting but can't send it anywhere else.

A device needs to reach the gateway once (directly, or through a relay in its config) to get the list, so for a site with no internet access at all, put at least one relay in the install config.

#### A list for one site

A client with several sites usually has a relay at each. Under **Applies To**, pick one of the client's sites instead of the whole client: the sites listed are the ones with devices. A device belongs to a site through the asset it's linked to (**Engine → Endpoints**, the device's asset, and the asset's **Site** in the CMDB). A device at a site with its own list gets that list **instead of** the client's list. Devices with no asset, or with an asset at no site or at a site without a list, get the client's list. Removing a site's list sends its devices back to the client's list at their next check-in. Both are in the audit log (`agent.site_relay_list_set`, `agent.site_relay_list_removed`).

### See and switch off relays

**Settings → Huxley Agent → Relays** lists every relay: its status (**Forwarding**, **Switched Off**, **Offline** after 10 minutes without a check-in, **Not Listening** when the device checks in but its relay service isn't running or can't open the port, or **Device Not Active**), the address it listens on, how many devices checked in through it in the last 10 minutes, and its connection counts. A device's page under **Engine → Endpoints** shows **Connected via** with the relay its last check-in came through.

With *Create enrolment tokens, and approve and revoke Huxley Agent devices* (`agent:manage`), **Switch Off** stops a relay within a minute: it closes its open connections and refuses new ones. **Switch On** undoes it. Both are in the audit log (`agent.relay_disabled`, `agent.relay_enabled`). Revoking the relay's device also stops the relay. Huxley can't make a device a relay; that takes the device's own config. The trigger event `agent.relay_added` fires when a device first reports itself as a relay.

### What a relay can and can't do

- It sees which devices connect, when, and how much they send. It can't see what they send: not tokens, inventory, scripts or results.
- If it changes a byte, the connection fails, and the device moves on to its next relay or route.
- If it stops forwarding, devices behind it go offline until it's back or they reach another route.
- It logs each connection (the source address, the bytes each way and how long it lasted) and each refusal, never what was sent.

The details are in the [threat model](agent-threat-model.md#agent-relay) and ADR-138.

## Databases on a client's network: tunnels

Database steps (`sql.query`, `sql.execute`, `redis.command`, `nosql.*`) normally connect from the Huxley server. A database on a client's network, which the server can't reach, can be reached **through a device with the agent** on that network, and so can a GraphQL API (see [Reach a GraphQL API through a Huxley Agent](integrations.md#reach-a-graphql-api-through-a-huxley-agent)): the device opens a TCP connection to the database for Huxley and copies bytes, nothing else. The Huxley server keeps the drivers and the database's login: the device never sees the credentials, and with the database's TLS on, it sees only ciphertext.

### Turn tunnels on for a device

Only the device's own config can turn tunnels on. Add a `[tunnels]` section with the databases the device may reach for Huxley (before any `[relay]` section):

```toml
[tunnels]
allow = ["sql.acme.local:1433", "10.1.2.3:5432", "10.1.2.0/24:6379"]
# max_tunnels = 32           # open at once
# idle_timeout_secs = 120    # closes a tunnel with no bytes either way for this long
# max_lifetime_secs = 900    # the longest a tunnel lives
# accept_pushed = true       # take an allowlist pushed by Huxley (below)
# shared_with = []           # organizations below this device's that may use it too (below)
```

Restart the agent. How entries match:

- `name:port` matches only that name (and port), as the connection asks for it. The device looks the name up in its own DNS.
- `ip:port` and `cidr:port` match an address, or a name whose addresses **all** fall inside.
- Loopback, link-local, cloud metadata (such as `169.254.169.254`, `168.63.129.16` and `fd00:ec2::254`) and the device's own addresses open only with an entry in this config that names them as an address (`127.0.0.1:5432`), so a broad entry can't reach services on the device itself. A pushed list can never allow them. Broadcast, multicast and unspecified addresses never open.
- An IPv6 address that embeds an IPv4 one (NAT64 `64:ff9b::/96`, 6to4 `2002::/16`, IPv4-mapped) is checked as that IPv4 address.
- A name is looked up once and only the addresses checked are dialled.

Then route a database connection through the device: see [Reach a database through a Huxley Agent](integrations.md#reach-a-database-through-a-huxley-agent).

### Push an allowlist from Huxley

You can also manage a client's allowlist centrally. It's signed **offline by your signing root**, like the policy, so neither Huxley nor anyone who breaks into it can change what devices reach:

1. Draft it under **Settings → Huxley Agent → Tunnel Allowlists** (with `agent:manage` at the organization's provider, whose root signs it: a client's own staff can't draft or upload one): pick the organization under **Applies To** and type the **Entries**, then **Add Draft**. Later, change the entries and **Save Draft**; leave them empty to lift the list. (API: `PUT /api/v1/agents/tunnels/allowlists/{orgId}` with `{"allow": [...]}` or `null`.)
2. Click **Download for Signing** to get `allowlist.json`, and sign it where your root lives: `huxley-root tunnel-sign --root root.json --state allowlist.json --out signed.json`. It shows every entry added or removed and asks you to type `sign`.
3. Upload `signed.json` under **Signed Allowlist** and click **Upload Signed Allowlist** (API: `POST /api/v1/agents/tunnels/allowlists`). The client's devices fetch it within a minute and check the signature against the root they pinned at enrolment. Each new list must have a higher version, so an old one can't be replayed. A device that lost its state (reinstalled, or its state folder deleted) holds no list, so its gateway's newest version is its floor: at its first check-in it refuses any older list, and opens no tunnel until it holds one that new.

How the two lists combine, on each device:

| The device's `allow` | A pushed list | What opens |
|---|---|---|
| set | none | the device's list |
| set | set | only targets in **both** lists |
| empty (`allow` left out) | set | the pushed list |
| empty | none | nothing |
| no `[tunnels]` section | any | nothing: tunnels are off |

So a pushed list can only narrow what the device's administrator allowed. It never adds to it. A device with `accept_pushed = false` ignores pushed lists.

### Share a device with organizations below its own

A device's tunnels serve **only its own organization's** database and GraphQL API steps. Being above an organization isn't enough: a routed connection skips your server's outbound rules, so an MSP's device would otherwise let a client's workflow reach the MSP's own network. To let an organization below the device's use it, for example a client's sites set up as organizations of their own, share it explicitly:

1. In Huxley, with `agent:manage` at the device's organization: `PUT /api/v1/agents/devices/{id}/tunnels/shares` with the organizations' IDs (or **Sharing** on the device under **Settings → Huxley Agent → Tunnels**). It's in the audit log (`agent.tunnel_shares_set`). `GET …/tunnels/shares` with `agent:read` shows the list, and **Tunnels** shows each device's sharing.
2. The device checks it too, so a compromised server can't share a device by itself. Sharing drafts the device organization's next pushed allowlist with the shares in it. Sign and upload it as above, and `huxley-root tunnel-sign` shows every share added or removed. Until then the device refuses those organizations' steps. You can instead list them in the device's own config (`shared_with = ["…"]`).

### See and switch off tunnels

**Settings → Huxley Agent → Tunnels** (API: `GET /api/v1/agents/tunnels`) lists the devices with `[tunnels]`, with the `agent:<device ID>` to give a connection's **Route**. For each one it shows whether it's connected for tunnels, how many entries its allowlists have (never the entries: they're the client's network), the pushed list's version, and the tunnels open, opened and refused. Tunnels open with one side closed and waiting for the other for more than 2 seconds show as **half-closed** (every tunnel is briefly while it closes; that isn't counted). A few for a short time are normal; many that stay mean a client or target is holding connections it no longer uses. A half-closed tunnel with no bytes either way ends after 30 seconds. With `agent:manage`, **Switch Off** turns a device's tunnels off at once: the gateway refuses new ones, and the device does too at its next check-in. **Switch On** undoes it (API: `POST /api/v1/agents/devices/{id}/tunnels/disable` and `…/enable`). Both are in the audit log (`agent.tunnels_disabled`, `agent.tunnels_enabled`). The trigger event `agent.tunnels_added` fires when a device first reports `[tunnels]`.

### What a tunnel can and can't do

- It opens only for a request signed by your dispatch key, for that device, valid for at most a minute and used once. The gateway can't open one by itself, and a recorded request can't be replayed.
- It opens only for a step in the device's own organization, or in an organization below it that you've shared the device with. Huxley and the device both check this. Client A's workflows never use client B's devices.
- It reaches only what the allowlists allow.
- The device logs each request (allowed or refused), the target, the bytes each way and how long it lasted, never the bytes. Huxley audits each tunnel (`tunnel.opened`, `tunnel.closed`, with `for: database` or `graphql`) with the run, step, connection, device and target. The step's ID is in the signed request, so the device's log and the gateway's `agent.tunnel_closed` carry it too.
- A pooled database session through a device is reused only by a step on the same route, and only while that device may still be used: once its tunnels are switched off, or it's unshared or disabled, the next step opens a new tunnel or fails.
- There's no approval quorum for tunnels: the allowlist is the client's consent, and the database's own login still applies. A server holding your dispatch key could reach any allowlisted database, so keep the lists narrow. A routed connection needs the database's TLS set to **Verify**, so the device carries only traffic it can't read.
- Switching tunnels off closes the device's open tunnels too, within seconds.

The details are in the [threat model](agent-threat-model.md#tunnels-to-the-lan-adr-151) and ADR-151.

## Network discovery from a device

An agent can scan the network it's on for Huxley's [network discovery](discovery.md), so you find the printers, switches and cameras that will never run an agent. It's off unless the device's own config names the networks it may scan. Huxley can never switch it on, or widen what's allowed.

### Turn discovery on for a device

Add a `[discovery]` section to the device's config (before any `[relay]` section):

```toml
[discovery]
allow = ["192.168.10.0/24", "10.20.0.0/16"]   # the networks Huxley may ask this device to scan
# exclude = ["192.168.10.0/28"]              # never these, even inside allow
# max_hosts = 4096                           # the most addresses one scan covers
# max_rate_pps = 50                          # probes a second, every method together
# max_concurrency = 64                       # probes waiting for an answer at once
# max_duration_secs = 1800                   # a scan stops after this long
# snmp = true                                # false: never send SNMP, even with credentials
# allow_public = false                       # true to allow public addresses in allow
```

Or, at install time, `huxley-agent setup --discovery-allow=192.168.10.0/24,10.20.0.0/16 [--discovery-exclude=…] [--discovery-max-rate=50]` writes the same section to `discovery.toml` beside the config (the installers' `DISCOVERY_ALLOW` options run it). The config's own `[discovery]` section wins over the file. `huxley-agent setup --discovery-allow=` (empty) removes it. Restart the agent's core afterwards.

The rules for `allow`:

- Each entry is a network in CIDR form (`192.168.10.0/24`) or a single address. IPv4 networks must be `/16` or narrower and IPv6 `/112` or narrower, and no scan covers more than `max_hosts` addresses.
- Public addresses need `allow_public = true`. Loopback, link-local, multicast and the device's own addresses are never scanned, whatever the list says.
- At most 256 entries.

Then switch discovery on in Huxley too, for the provider's policy and for the client: see [Scanning through an agent](discovery.md#scanning-through-an-agent). The device's heartbeat tells Huxley that discovery is configured, and how many entries `allow` and `exclude` have, never the entries themselves.

### What a scan does

The scan runs in its own process, `huxley-agent scan` (see [The agent's processes](#the-agents-processes)). For each scan it:

1. reads the device's ARP and neighbour tables (Linux: netlink, or `/proc/net/arp`; macOS: `arp -an` and `ndp -an`; Windows: IP Helper's `GetIpNetTable2`);
2. sends one UDP datagram to port 9 (discard) of each address on the subnets the device is attached to, so the neighbour tables fill in, and reads them again;
3. pings each address, where the system lets unprivileged programs ping: always on macOS and Windows (`IcmpSendEcho2`), and on Linux when `net.ipv4.ping_group_range` includes the scan user's group. Otherwise the scan says ICMP is unavailable and goes on without it;
4. tries a TCP connection to each port asked for, closing it at once: no banners are read. A refused connection counts as a closed port (on Windows too, where the scan tells the system not to retry it). With `httpHead`, it sends `GET /` to the web ports it found open and keeps the `Server` header and the page title, one record for each port that said something: plain HTTP on 80, 8000, 8008 and 8080, and HTTPS on 443, 4443, 5001, 8006, 8443 and 9443. Over HTTPS it takes any certificate, since it only reads a title. It speaks TLS 1.3 and 1.2 only, and no other TLS stack is added for older devices: a device that offers only TLS 1.1 or older gives no title, and its record says **legacy TLS only** instead (the device answered with an older version or a `protocol_version` alert). It reads at most 32 KiB for at most 3 seconds a request, the TLS handshake included. It follows up to 3 redirects, each over a new connection, `http` or `https` only, to the same port or another port the scan asked for, and only to the same address or another address the scan probes anyway: inside the scan's ranges as the device's `[discovery]` config cut them down, never the device's own addresses. It never follows a redirect to a host name, because the scan resolves no names, so a name could lead it outside the scan's ranges. When it followed redirects, the record has the last URL it asked (`url`): if that's another address, the title is that page's, not the host's own, and classification doesn't use it. Classification uses the host's own page that says the most (a title before a `Server` header alone). A redirect it doesn't follow leaves the redirect page's own title. Addresses off the attached subnets that haven't answered get the first four ports only, unless one answers;
5. with SNMP in the scan (a [profile's SNMP credentials](discovery.md#snmp)) and `snmp` not `false`, asks each host it found, and each address that answered SNMP before, over UDP port 161: GET and GETBULK of a fixed list of read-only tables (the system group, interfaces, ARP, ENTITY, LLDP, CDP, the bridge tables, printer, UPS and storage), with each credential in turn until one answers. At most 25 rows a request, one request at a time per host and 10,000 values a host. It never sends SNMP `SET`.
6. asks what devices offer, on the subnets it's attached to that the scan's ranges overlap:
   - **mDNS (Bonjour):** lists the service types the subnet announces, plus a fixed list of the types that say most about a device (printers, cameras, media and smart-home devices, file sharing), then each type's instances with their port and TXT records. It listens on UDP 5353 alongside the system's own responder (Avahi, mDNSResponder) for the length of the scan, announces nothing and answers no one;
   - **SSDP (UPnP):** sends one `M-SEARCH` per subnet and, for each device that answers, fetches the description its `LOCATION` points to, only over plain HTTP from that device's own address, at most 64 KiB. Descriptions with a DTD are refused (no XML entities are ever expanded);
   - **NetBIOS:** sends a node-status query to UDP 137 of each IPv4 host found, and one more if it stays quiet, for its computer name, workgroup and MAC address.

   Answers from addresses outside the scan's ranges are dropped unread.

It never sends exploits, guesses passwords or changes anything. Every probe shares one rate limit, the lower of the scan's `ratePps` and `max_rate_pps`. The scan stops at `max_duration_secs` and reports what it found by then. One scan runs at a time.

### What a scan can and can't do

- It runs only for a job signed by your dispatch key, for that device and organization, valid for at most an hour and used once. The core checks the signature, the policy's discovery switch and the client's, and cuts the ranges down to what `[discovery]` allows. It reports the rest as **refused**, never probes them, and logs the job (accepted or refused) in the local audit log.
- SNMP credentials reach the device sealed to its own key for that scan. Only the core opens them; it hands them to the scan process for that scan, and keeps them in memory only. They're never logged (the local log names their slots only) or sent back.
- The scan process holds no keys and reads no config. It gets the job from the core and hands its results to the network process, which sends them to the gateway in pieces. It can't reach the gateway, the core's main socket or the relay.
- On Linux it confines itself further: seccomp lets it open only IP, netlink and Unix sockets (no raw or packet sockets) and never run a program, and Landlock lets it read only `/proc/net`. The mDNS and SSDP searches need nothing more: plain UDP sockets that join a multicast group.
- On Windows the installers add one inbound firewall rule for the scan service's SID: UDP 5353 (mDNS answers) from the local subnet. SSDP and NetBIOS answers come back to the port the scan sent from, which the firewall lets through as replies.

The details are in the [threat model](agent-threat-model.md#network-discovery-adr-158) and ADR-158.

## What clients see and control

In the client portal, under **Huxley Agent**, a client's administrators (`portal.agent:read`) see:

- their devices, with each one's ceiling, version and last check-in;
- their own **relays**: each one's status (**Online**, **Offline**, **Not Listening**, **Not Approved** or **Switched Off**), the address it listens on, how many devices connect through it and when it was last seen, and the relay lists you push to their devices, if any (the client's and any site's). They can't change either;
- certificate fingerprints to check the connection themselves, and your **signing root**: whether it's kept offline or in a key service, and its fingerprint;
- every run on their devices: script and version (or ad-hoc), who approved it, status, exit code and the first lines of output, with **Export for Audits (CSV)**.

With `portal.agent:manage`, they can **lower** what the agent may do on their devices (to inventory only, or approved scripts only), and turn ad-hoc scripts off. Huxley stops sending scripts as soon as they save; devices enforce it themselves once the next signed policy includes it. They can also require **co-approval**: up to five approvals from their own approvers (`portal.agent:approve`) as well as yours. Their approvals never count towards yours, or yours towards theirs. See [Client portal](portal.md#huxley-agent).

Under **Secret Bindings**, they see which of their vault items fills each of your scripts' bound secrets on their devices. Their approvers (`portal.agent:approve`) can bind one of their own items, approve a binding with their passkey, and revoke one. They can't bind another organization's item, or bind for another organization's devices.

## Use the agent in workflows

The workflow editor has these steps, under **Actions** and **Data**:

| Step | Does | Output |
|---|---|---|
| **Run a script on devices** (`core.agent.run_script`) | Runs an approved library script (`script`: its key; `version` optional) on `devices` (up to 25 device IDs, of one client), with `parameters`, and `secrets` (the vault item for each of the script's secrets). With `wait` (the default), it waits for every device to finish. | `tasks` (each with `id`, `deviceId`, `hostname`, `status`, `exitCode`, `stdout`, `stderr`, `reason`) and `allSucceeded` |
| **Get a device task** (`core.agent.get_task`) | One task, by `task_id`. | The task |
| **List devices** (`core.agent.list_devices`) | Devices in the run's organization and below, optionally by `status` and `os`, or only those not seen for `offline_minutes` (to wait longer than `agent.device_offline`'s 10 minutes). | `devices` |
| **Get a device’s inventory** (`core.agent.get_inventory`) | A device's latest inventory, by `device_id`. | The inventory |
| **Revoke a device** (`core.agent.revoke_device`) | Revokes a device (`device_id`, with an optional `reason`), for example from an EDR alert. It must enrol again. | The device |
| **Quarantine a device** (`core.agent.quarantine_device`) | Quarantines a pending or active device until staff approve it again. No step approves a device. | The device |
| **Sync a device to its asset** (`core.agent.sync_inventory`) | Merges a device's latest inventory into its asset, by `device_id`; `create_missing` (default true) and `conflict` (`manual_wins`, the default, or `source_wins`). | `{ deviceId, assetId, outcome, problem, synced }` |
| **Get agent evidence** (`core.agent.get_evidence`) | The agent evidence snapshot for an organization (`org_id`, `days` from 1 to 366, default 30). See below. | The evidence |

- A workflow reaches only devices in its own organization and below.
- **Secrets:** in the step's **Secrets**, choose a vault item for each secret the script asks for. The workflow holds only the items' IDs (`secrets: { admin_password: <vault item id> }`); the values never pass through it, its context or its run history. Whoever the run acts as needs `vault:reveal` where each item is: the person who started it, or the workflow's run-as service account for scheduled and triggered runs. A run with no identity can't fill secrets.
- A retried step finds the tasks it already made, instead of running the script again.
- A waiting step checks its tasks every 10 seconds. By default it waits as long as an offline device may still pick the task up, plus the script's timeout. The step's `timeout` overrides that.
- Script output (`stdout`, `stderr`) comes from the device: don't use it to decide anything sensitive without checking it.

Trigger events: `agent.device_enrolled`, `agent.inventory_changed`, `agent.task_finished` (with `taskId`, `deviceId`, `scriptId`, `version`, `status` and `exitCode`), `agent.task_rejected` (the device refused the task), `agent.device_offline` (an active device hasn't called in for 10 minutes; with `deviceId`, `hostname` and `lastSeenAt`), `agent.device_online` (with `offlineSince`) `agent.relay_added` (a device reported itself as a relay; with `deviceId`, `hostname` and `listen`) and `agent.script_approval_needed` (a script version was published where the agent is set up, so devices won't run it until approvers sign it; with `scriptId`, `key`, `name`, `language`, `version`, `publishedById` and `link`).

### Evidence for audits and GRC

"Who can run code on our endpoints, and what did they run?" is a common audit question. The **Get agent evidence** step, and the API's `GET /api/v1/agents/evidence?orgId=…&days=30` (`agent:read`), answer it with one snapshot. It's metadata only: no script sources, output or secrets.

| Part | What it holds |
|---|---|
| `root` | The signing root's fingerprint and `custody` (`offline` or `kms`) |
| `policy` | The signed policy in force: version and date, the ceiling, whether ad-hoc scripts are allowed, the quorum and author rule, post-quantum approvals, the client's co-approval quorum, CLI-only rules, revoked approvals |
| `controls` | The client's own controls from the portal: ceiling, ad-hoc, co-approvals |
| `approvers` | Your live approvers (and how many have a post-quantum key) and the client's own |
| `devices` | Devices by status, and active devices by installed ceiling |
| `runs` | Runs in the period by status, ad-hoc runs, and per script version or ad-hoc run: runs, successes, failures, rejections, who approved it and when it last ran |

The built-in template **Compliance test: only signed, approved code runs on endpoints** records this as a [compliance control test](compliance.md#automated-control-tests) every morning. It passes when a policy signed by an offline root is in force, approvals need both the passkey and the post-quantum signature, and no device refused a task in the last 30 days. To build your own:

```yaml
steps:
  - id: evidence
    type: core.agent.get_evidence
    with: { days: 30 }
  - id: record
    type: core.grc.record_test
    with:
      test_id: "<the control test's ID>"
      passed: >-
        {{ steps.evidence.output.policy is not none
           and steps.evidence.output.policy.requirePostQuantum
           and steps.evidence.output.root.custody == 'offline'
           and (steps.evidence.output.runs.byStatus.rejected or 0) == 0 }}
      data: "{{ steps.evidence.output }}"
```

## Technical details

The rest of this page is for the people who run the Huxley server, hold the signing root, or package and update the agent. The API for everything here is under `/api/v1/agents`; see the [API reference](https://docs.usehuxley.io/api/reference/). It answers `404` while the agent is off.

### How it fits together

- **The agent gateway** is its own process, `huxley agent-gateway`, in its own container. It's the only part agents talk to. Agents connect out to it on port 8444 with mutual TLS 1.3, and **post-quantum key exchange (X25519MLKEM768) is the only kind it accepts**.
- **It has its own database login**, a member of the `huxley_agent_gateway` role and nothing else. That role reaches only the agent tables, plus the one data key that seals the agent CA. It can't read users, the vault, workflows or the audit log, approve devices or extend enrolment tokens.
- **The Huxley server** creates the agent CA (ECDSA P-384, separate from the runner CA) when the agent is turned on, and rotates it yearly. It signs tasks, and copies what the gateway records into the audit log.

Device certificates last 7 days. The agent renews its certificate with the same key two days before it expires. Revoking a device takes effect on its next call.

### Turn the agent on

#### Docker Compose

1. Re-run `./install.sh`. It generates `secrets/agent_gateway_db_password` and `secrets/agent_gateway_db_url`, and never overwrites existing files.
2. In `.env`, set `HUXLEY_AGENTS_ENABLED=true`, and `HUXLEY_AGENT_DOMAIN` to the name agents will use, for example `agents.example.com`.
3. Start the gateway:

   ```sh
   docker compose --profile agents up -d
   ```

   A one-off `agent-gateway-login` service creates the gateway's database login first.
4. Point DNS for `HUXLEY_AGENT_DOMAIN` at the host, and open TCP 8444. TLS ends at the gateway, so don't put it behind Caddy or an HTTP proxy.

The gateway gets only its own login and the KEK, never the server's database login, and sits on its own network with PostgreSQL.

To serve agent updates, copy the release repository into `agent-updates/` next to `docker-compose.yml` (`install.sh` creates the folder). The gateway reads it read-only, so you can update it in place. While it's empty, devices are told no update is available. See [Updates](#updates).

#### Kubernetes (Helm)

```yaml
agents:
  enabled: true
  gateway:
    hosts: [agents.example.com]
    database:
      existingSecret: huxley-agent-gateway-db   # key: password
```

The chart adds a Deployment (two replicas), a `LoadBalancer` Service on 8444 (use a TCP load balancer, not the HTTP ingress), a NetworkPolicy that allows only DNS and PostgreSQL out, and a post-install Job that creates the gateway's login. If the KEK lives in a key service (Vault, Azure Key Vault or AWS KMS), add it to `agents.gateway.networkPolicy.extraEgress`. See [Kubernetes](kubernetes.md#the-huxley-agent).

To serve agent updates, put the release repository on a volume and mount it read-only into the gateway:

```yaml
agents:
  gateway:
    updates:
      enabled: true
      existingClaim: huxley-agent-updates   # ReadOnlyMany or ReadWriteMany with several replicas
      # or any volume source instead:
      # volume: { nfs: { server: nfs.internal, path: /huxley/agent-updates } }
```

#### Elsewhere

Create the login yourself, as a database user with `CREATEROLE`:

```sh
huxley admin agent-gateway-login --name huxley_gateway --password-file ./gateway-password
```

Then run `huxley agent-gateway` with:

| Setting | Value |
|---|---|
| `HUXLEY_AGENTS__ENABLED` | `true`, on the server too |
| `HUXLEY_AGENTS__GATEWAY__DATABASE_URL` (or `_FILE`) | A URL for that login |
| `HUXLEY_AGENTS__GATEWAY__HOSTS` | The names agents use, for example `[agents.example.com]`. The gateway's certificate covers them. |
| `HUXLEY_AGENTS__GATEWAY__BIND` | Default `0.0.0.0:8444` |
| `HUXLEY_AGENTS__GATEWAY__PUBLIC_ADDRESS` | Where agents connect, `host:port`, written into install configs. Default: the first host and the bind port. |
| `HUXLEY_AGENTS__GATEWAY__MAX_CONNECTIONS` | Database connections. Default 10. |
| `HUXLEY_AGENTS__GATEWAY__UPDATES_DIR` | The agent update repository. Unset: no updates are served. |
| `HUXLEY_CRYPTO__*` | The same KEK settings as the server |

The gateway refuses to start with the server's own database login. If the agent CA doesn't exist yet, it waits until the server has made it. See [Configuration](configuration.md) for how settings are given.

#### Backups

The gateway's login lives in PostgreSQL's roles, not in the database, so `pg_dump` doesn't carry it. After a restore, run `huxley admin prepare-restore`, then recreate the login as [Backup and restore](backup.md#restore-from-a-backup) describes.

### The config file

| Key | Meaning |
|---|---|
| `gateway` | The gateway's `host:port` |
| `server_name` | The name the gateway's certificate must carry |
| `enrollment_token` | The enrolment token. Needed only until the device has enrolled. |
| `ceiling` | `inventory`, `scripts` or `scripts+adhoc`. Missing or unknown means `inventory`. |
| `root_key` | The signing root's public key. Without it the device accepts no policy, so it runs no scripts. |
| `ca_pem` | The agent CA certificates the gateway must chain to |
| `state_dir` | Keys, state and the local audit log. Default `/var/lib/huxley-agent`, `/Library/Application Support/Huxley Agent` or `C:\ProgramData\Huxley\Agent`. |
| `update_root` | The pinned update root. Default `/etc/huxley-agent/update-root.json`, `/Library/Application Support/Huxley Agent/update-root.json` or `C:\ProgramData\Huxley\Agent\update-root.json`. Without it the agent never updates itself. |
| `relays` | Relays to reach the gateway through, as `host:port`, tried in order. See [Devices without internet access: relays](#devices-without-internet-access-relays). |
| `proxy` | An HTTP proxy (`host:port`) that accepts `CONNECT`, tried after the relays. See [Proxies](#proxies). |
| `proxy_username`, `proxy_password` | HTTP Basic credentials for `proxy`, sent only to it. Also the account for NTLM, and for Negotiate (on Linux and macOS, Kerberos with the password where GSSAPI can). |
| `proxy_negotiate` | `true` (the default) to answer `proxy`'s Negotiate (Kerberos) and NTLM challenges as this machine; `false` for Basic only. See [Proxies that want Kerberos or NTLM](#proxies-that-want-kerberos-or-ntlm). |
| `system_proxy` | `true` (the default) to also try `HTTPS_PROXY` and the operating system's proxy settings after `proxy`; `false` to not look. |
| `proxy_pac` | Windows and macOS: the URL (`http://` or `https://`) of a proxy auto-config (PAC) file, evaluated by WinHTTP or CFNetwork. Ignored, with a warning, on Linux and with `system_proxy = false`. |
| `proxy_auto_detect` | Windows: `true` to look for a PAC file with WPAD. Default `false`. Ignored, with a warning, elsewhere. |
| `pushed_relays` | `true` (the default) to also try the relay list Huxley pushes for the device's organization, after `relays`; `false` to ignore it. See [Push a relay list from Huxley](#push-a-relay-list-from-huxley). |
| `direct` | `true` (the default) to try the gateway directly after the relays and the proxies; `false` to never connect directly. |
| `[relay]` | Makes this device a relay for others: see [Make a device a relay](#make-a-device-a-relay). |
| `[tunnels]` | Lets Huxley reach databases through this device: see [Databases on a client's network: tunnels](#databases-on-a-clients-network-tunnels). |
| `[discovery]` | Lets Huxley ask this device to scan networks: see [Network discovery from a device](#network-discovery-from-a-device). Also read from `discovery.toml` beside the config. |
| `socket`, `exec_socket`, `relay_socket`, `scan_socket`, `scan_results_socket`, `net_user`, `net_uid`, `relay_user`, `scan_user` | The local sockets and the network, relay and scan processes' accounts. Leave them at their defaults. |

```toml
gateway = "agents.example.com:8444"
server_name = "agents.example.com"
enrollment_token = "hxae_…"
ceiling = "scripts"
root_key = "ed25519+slh-dsa-sha2-256s:…"
ca_pem = """
-----BEGIN CERTIFICATE-----
…
"""
```

### The agent's processes

The agent is one binary, `huxley-agent`, run as five services:

| | Core | Network | Exec | Relay | Scan |
|---|---|---|---|---|---|
| Does | Holds the identity key, the key for sealed secrets, the state and the local audit log. Checks every task. **No network.** | Talks to the gateway. Holds no keys: the core signs its TLS handshakes. | Runs the scripts the core has verified, with the device's network. Holds no keys. | Only on a relay: takes other devices' connections on the LAN and passes them to the gateway. Holds no keys and can't reach the core. Idle otherwise. | Only with `[discovery]`: scans the networks the core has checked a job for. Holds no keys, reads no config, and can't reach the gateway. Idle otherwise. |
| Linux (systemd) | `huxley-agent-core`, root; seccomp and Landlock (Linux 6.7+) refuse IP sockets, and the unit adds `IPAddressDeny=any` | `huxley-agent-net`, user `huxley-agent`; refuses to run as root | `huxley-agent-exec`, root; runs from `/run/huxley-agent/exec.sock` (0600), each run in `/var/lib/huxley-agent-exec` | `huxley-agent-relay`, user `huxley-agent-relay`; refuses to run as root or as `huxley-agent` | `huxley-agent-scan`, user `huxley-agent-scan`; refuses to run as root, `huxley-agent` or `huxley-agent-relay`; seccomp (IP, netlink and Unix sockets only; no programs) and Landlock (`/proc/net` only) |
| macOS (launchd) | `com.usehuxley.agent.core`, root, under a launchd sandbox profile that refuses IP traffic | `com.usehuxley.agent.net`, user `_huxleyagent` | `com.usehuxley.agent.exec`, root; runs from `/var/run/huxley-agent/exec.sock` | `com.usehuxley.agent.relay`, user `_huxleyagentrelay` | `com.usehuxley.agent.scan`, user `_huxleyagentscan` |
| Windows (services) | `HuxleyAgentCore`, LocalSystem; Windows Firewall blocks its service SID both ways; keys encrypted with DPAPI | `HuxleyAgentNet`, `NT SERVICE\HuxleyAgentNet` | `HuxleyAgentExec`, LocalSystem; runs from the pipe `\\.\pipe\huxley-agent-exec`, which admits only SYSTEM; each run in `C:\ProgramData\Huxley\Agent\runs` | `HuxleyAgentRelay`, `NT SERVICE\HuxleyAgentRelay` | `HuxleyAgentScan`, `NT SERVICE\HuxleyAgentScan` |

The core and the network process talk over `/run/huxley-agent/core.sock` (macOS: `/var/run/huxley-agent/core.sock`; Windows: `\\.\pipe\huxley-agent-core`), and each checks who's on the other end. On Windows the network and exec processes also check that the pipe's server is the core: the `HuxleyAgentCore` service's process, or a pipe owned by SYSTEM or Administrators. The core checks everything the network process brings back: a certificate must chain to a pinned CA, carry this device's key and name this device. Why a third process? Anything the core started would inherit its no-network sandbox, which can't be undone. A compromised exec process can run code as root on its own device, but can't sign anything, open secrets or approve a script.

Why a fourth? The relay is the only part that takes connections from the LAN. It runs under its own account, which can't open the core's socket, and talks only to the network process, over `/run/huxley-agent-relay/relay.sock` (macOS: `/var/run/huxley-agent-relay/relay.sock`; Windows: `\\.\pipe\huxley-agent-relay`). The network process tells it where to listen and whether the gateway lets it forward, and passes its connection counts on in the heartbeat. A bug in the relay's listener can't get the device's TLS handshakes signed.

Why a fifth? The scanner sends probes to whole networks and parses what comes back, so it gets its own account too. It takes jobs the core has already verified from `/run/huxley-agent/scan.sock` (0600, owned by the scan user; Windows: `\\.\pipe\huxley-agent-scan`, which admits only the scan service), and hands its results to the network process over `/run/huxley-agent-scan/results.sock` (Windows: `\\.\pipe\huxley-agent-scan-results`). It checks that each socket's server is the core or the network process. A bug in its parsers can't reach a key, the gateway or the relay.

**The identity key** is ECDSA P-256:

- **Linux:** in the TPM 2.0 when the kernel exposes one (`/dev/tpmrm0`): a primary key under the owner hierarchy, made in the TPM and unable to leave it. Otherwise, and when the owner hierarchy has a password, a root-only file.
- **Windows:** in the TPM when there is one: a non-exportable machine key (*Huxley Agent Identity*) in the Microsoft Platform Crypto Provider. Otherwise, a DPAPI-encrypted file. The CNG calls are in `huxley-agent-tpm-win`, one of the workspace's four crates with `unsafe` code (the others: `huxley-agent-gss`, which calls GSSAPI for proxy authentication on Linux and macOS, `huxley-agent-macos`, which has CFNetwork evaluate PAC files, and `huxley-agent-netwin`, the network scanner's ICMP, neighbour-table and connect calls on Windows).
- **macOS:** a root-only file for now. The Secure Enclave follows once the agent is signed with the project's Apple Developer ID.

A device keeps the backing it enrolled with, since its certificate is bound to the key. A device enrolled with its TPM stops with a clear message if the TPM is missing or was cleared, rather than quietly making a new key. Enrol it again in that case.

On the device:

- `huxley-agent status` shows the gateway, the routes to it (relays, proxies, direct), whether the device is a relay, the ceiling, enrolment status, device ID, key backing, organization, certificate expiry, the pinned signing root's fingerprint, the policy version and the pinned CAs' SHA-384 fingerprints.
- `huxley-agent verify-log` checks the local audit log's hash chain. The log records the core starting, enrolment, certificates, status changes, every policy and task accepted or refused, updates, and any signing request it refused.

#### What a script sees

- **Parameters:** a JSON file whose path is in `HUXLEY_PARAMETERS`. They're never substituted into the source. PowerShell: `$p = Get-Content $env:HUXLEY_PARAMETERS | ConvertFrom-Json`. Python: `json.load(open(os.environ["HUXLEY_PARAMETERS"]))`.
- **Secrets:** when the script asks for any, a root-only JSON file in `HUXLEY_SECRETS`, with each secret by name (`{ "admin_password": "…" }`), overwritten afterwards. PowerShell: `$s = Get-Content $env:HUXLEY_SECRETS | ConvertFrom-Json`. Python: `json.load(open(os.environ["HUXLEY_SECRETS"]))`. Their values are replaced with `[secret]` in the output.
- **`HUXLEY_TASK_ID`:** the task's ID.
- **Environment:** clean, with a standard `PATH`, in the run's own working directory.
- **How it runs:** `pwsh -NoProfile -NonInteractive -File` for PowerShell 7, `python3` for Python. The source is hashed again just before it runs.
- **Limits:** the timeout (at most an hour) kills the whole process tree. Output is capped at 512 KiB.
- **Account:** root or SYSTEM. The approval names the account.

### The signing root and policy

The root's private key is **never on the Huxley server**. You keep it offline; Huxley stores only its public key and the policies it signed.

`huxley-root` is a separate, small program for the machine that holds the root, ideally one that's never online. It makes **no network calls**: you carry files to and from it. Security-key support is a build feature: `cargo build -p huxley-root --features fido2` (it needs hidapi).

- `huxley-root init --org <provider org id> --keys 2 --out root.json` makes the root and wraps it under each FIDO2 security key in turn (with `hmac-secret` and a PIN). It needs at least two keys, so losing one doesn't lose the root. `root.json` is useless without one of them, so back it up anywhere. It prints the public key to register and the fingerprint to compare.
- `huxley-root add-key --root root.json --label "spare"` wraps the root under one more key.
- `huxley-root show --root root.json` prints the public key and fingerprint again.
- `huxley-root sign --root root.json --state policy.json --out upload.json` signs a policy.

To set it up:

1. **Register the root** under your provider organization: in **Settings → Huxley Agent → Signing Root and Policy**, paste the public key `huxley-root init` printed, choose how it's kept, and select **Register Root**. Compare the fingerprint shown with the one `huxley-root` printed. Or use `POST /api/v1/agents/root` with `orgId`, `publicKey` and `custody` (`offline` or `kms`). This needs `agent:manage` and works once; after that, changing the root takes a rotation.
2. **Sign the policy.** Select **Download Policy for Signing** (or save the JSON from `GET /api/v1/agents/policy?orgId=…`) as `policy.json`. It holds the current policy and a draft of the next one: dispatch keys, approvers and their rules, revoked approvals and per-client limits. `huxley-root sign` checks the current policy against the root and prints what the draft changes. Security-relevant changes are marked `!`: a new dispatch key or approver, approvals without their post-quantum half, a new approval origin, a lower quorum, ad-hoc scripts or network discovery turned on, CLI-only rules loosened, and so on. Type `sign`, then touch a key.
3. **Upload** `upload.json` under **Upload Signed Policy**, or with `POST /api/v1/agents/policy`. The card then shows the policy version devices get.

The server checks an uploaded policy as devices do, and devices check it again: it must be signed by the pinned root, be newer than the one held, and list only suites the agent supports. Devices ask for a new policy every five minutes. The policy's quorum rules decide whether authors may approve their own versions; the default allows it, so one person can run an MSP.

**Rotating the root:** run `huxley-root sign` with `--next-root next.json`, so the policy names the next root and both sign it. Devices then pin the new root.

**Other rules,** set with `PUT /api/v1/agents/policy-rules` (`adhocEnabled`, `cliOnlyAdhoc`, `cliOnlyScripts`, `discoveryEnabled`), are the same switches as in **Settings → Huxley Agent**, and like them change only the next draft.

### What a device checks before running anything

A device runs a script only from a **task** that passes every check in its core. A task carries the **envelope** (signed by a dispatch key the policy lists, naming this task, this device and organization, a single-use nonce, when it's valid (at most 7 days), the parameters, the account and the limits), the approved **statement** (which names the script's secrets, if it has any) and its **approvals**, the **source** and **parameter schema**, optional **secrets** sealed to the device's `x25519+ml-kem-1024` key for this task, and the signed **bindings** for any secrets bound per client.

The core refuses the task unless:

1. A dispatch key in the current policy signed the envelope, and hasn't expired.
2. The envelope is for this device and its organization.
3. It's valid now, and its nonce hasn't been seen.
4. Both the installed ceiling and the policy's ceiling for this client allow scripts (and ad-hoc scripts, for an ad-hoc run).
5. The statement is the one the envelope names, for this provider; the script belongs to the provider or this device's client; and the source and schema hash to what was approved, for the envelope's account.
6. Enough distinct approvers in the policy approved it: revoked approvals don't count, both halves are needed unless the policy says otherwise, approvals must come from an origin the policy lists, and CLI-only scripts need CLI approvals. A client's co-approvals are counted separately.
7. The parameters fit the approved schema (for ad-hoc runs, they're exactly the approved ones, and this device is listed).
8. The secrets are exactly the ones the envelope names (by their SHA-384), or there are none; and only a statement that declares secrets gets any.
9. When the statement limits a secret to some vault items, the envelope names one of them as the item that filled it. When the statement **binds** a secret per client, the task carries a signed **binding** for this device's organization that names that item (or, if the secret is limited too, the item is on the list). Each binding must be for this script, a secret it binds and this organization, and approved by enough approvers the policy allows for that organization (the provider's or its own), none of them revoked.
10. Once the secrets are opened, just before the run, each one's name is one the statement declares. Otherwise the task is reported as `rejected` and nothing runs.

Every verdict goes in the device's local audit log, with the reason when a task is refused, and is reported back to Huxley.

**Running from the API:** `POST /api/v1/agents/tasks` with `scriptId`, `deviceIds`, `parameters`, `timeoutSecs`, `expiresInMinutes` and, for a script with secrets, `secrets` (`{ "<name>": "<vault item id>" }`, needing `vault:reveal` where each item is). Huxley builds one task per device, signs it with the provider's **dispatch key** (made when the draft policy is first opened, encrypted with the provider's data key, unreadable by the gateway, renewed a month before its year runs out), and checks it with the same verifier the device runs before queuing it. Runs past the passkey limits answer `428` (`passkey-confirmation-required`); get the statement to sign from `POST /api/v1/agents/tasks/confirm` and send it back as `confirmation`. Standing approvals work the same way, through `/api/v1/agents/standing-approvals/confirm` and `/api/v1/agents/standing-approvals`. Task status runs `queued` → `delivered` → `accepted` or `rejected`, then the outcome.

### Updates

Agents update through **The Update Framework** (TUF) with hybrid post-quantum keys. The root is kept offline and signed with `huxley-root`; the timestamp, snapshot and targets keys are online `ed25519+ml-dsa-87` keys. Versions never go back, expired metadata is refused, and the metadata files can't be mixed and matched.

**Rolling out.** Point the gateway at the repository with `agents.gateway.updates_dir` (in Docker Compose, the `agent-updates/` folder; in Helm, `agents.gateway.updates`; see [Turn the agent on](#turn-the-agent-on)). Devices ask every 6 hours, over their own connection, and fetch a release in 512 KiB pieces. They verify every signature and hash themselves; the gateway only chooses **which** release. Each provider sets its rollout under **Settings → Huxley Agent → Updates**, or with `GET` and `PUT /api/v1/agents/updates` (`agent:manage` to change it):

- **Canary devices (%)** (`canaryPercent`, default 10): a stable share of devices gets a new version first.
- **Delay for everyone else (hours)** (`delayHours`, default 24): everyone else waits this long after a version first appears, and until at least one of your devices reports running it.
- **Pin to version** (`pinnedVersion`): stay at or below this version.
- **Pause Updates** (`paused`): nobody moves.

The same card shows which agent versions your active devices run.

**Applying.** A device pins the update root at install (`update_root`, or `update-root.json` in its default place). Without it, the agent doesn't ask for updates. The packages will ship it once the project's release root exists; until then, update devices by redeploying the package. The core verifies the metadata, takes only a newer release listed for its own platform, and checks the file's length and SHA-384. The exec process then starts the installer apart from itself (`systemd-run` with `dpkg -i` or `rpm -U`, `installer -pkg`, or `msiexec /i /qn`), because the package restarts the agent. The local log records `update.verified`, `update.installing`, `update.install_started` or `update.install_failed`, and `update.refused`.

**Building the repository** (`repo/` holds `N.root.json`, `timestamp.json`, `snapshot.json`, `targets.json` and `targets/`):

```sh
# Online keys (keep them as CI secrets):
huxley agent release keygen --out timestamp.key   # prints the public key
huxley agent release keygen --out snapshot.key
huxley agent release keygen --out targets.key
# The root: a draft, signed offline, then added (checked against the chain).
huxley agent release root-draft --repo repo --root-key "<root public key>" \
  --timestamp "<…>" --snapshot "<…>" --targets "<…>" --out root.draft.json
huxley-root tuf-sign --root root.json --draft root.draft.json --out 1.root.signed.json
huxley agent release root-add --repo repo 1.root.signed.json
# Each release; then a fresh timestamp at least weekly.
huxley agent release add --repo repo huxley-agent_1.2.0_amd64.deb \
  --version 1.2.0 --platform linux-x86_64-deb \
  --timestamp-key timestamp.key --snapshot-key snapshot.key --targets-key targets.key
huxley agent release timestamp --repo repo --key timestamp.key
huxley agent release check --repo repo   # verifies everything as an agent would
```

Platforms are named like `linux-x86_64-deb`, `linux-x86_64-rpm`, `macos-universal-pkg` and `windows-x86_64-msi`. A Linux device takes `deb` when it has `dpkg`, and `rpm` otherwise. To rotate the update root, the current holder adds their signature to the new holder's with `huxley-root tuf-sign --signed …`. Every release file can also carry a detached signature (`huxley agent release sign-file`, which writes a `.hxsig` file), checked with `huxley agent verify FILE --key …`.

### Sign releases with your own certificate

If you want your own name on the agent, for example so EDR allowlists, WDAC, AppLocker or Santa trust your publisher, re-sign the official release with `huxley agent sign`. Run it where your keys live. **Your keys never touch the Huxley server.**

1. **Make your own release keys:** a release key for detached signatures, an update root kept offline with `huxley-root`, and online timestamp, snapshot and targets keys, as above.
2. **Re-sign each release:**

   ```sh
   huxley agent sign huxley-agent-1.2.0-x64.msi \
     --upstream-repo ./huxley-repo --upstream-root ./huxley-update-root.json \
     --sign-with 'signtool sign /fd sha256 /tr http://timestamp.digicert.com /td sha256 /a "%HUXLEY_SIGN_FILE%"' \
     --key own-release.key --out signed/
   ```

   It first checks the file is a genuine release: listed in the upstream repository, verified from the root you pinned, or (with `--upstream-key`) carrying the upstream `.hxsig`. It copies it to `--out`, runs your `--sign-with` command on the copy (the file is in `HUXLEY_SIGN_FILE`, the platform in `HUXLEY_SIGN_PLATFORM`), writes your `.hxsig`, and prints the `huxley agent release add` command for your repository. The command must change the file. For macOS, use `productsign` to a temporary file, then `xcrun notarytool submit --wait` and `xcrun stapler staple`. Linux packages need no `--sign-with`: your `.hxsig` is their signature.
3. **Serve your repository** at `providers/<your provider organization ID>/` under the gateway's `updates_dir`. The gateway serves it to your devices instead of the official one, with the same rollout settings.
4. **Pin your update root** on devices with `update_root = "/etc/huxley-agent/own-update-root.json"`, deployed through your own channel.
