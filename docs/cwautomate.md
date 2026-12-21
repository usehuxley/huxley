# ConnectWise Automate

The ConnectWise Automate pack connects Huxley to your Automate server. It keeps Automate's computers in Huxley as your clients' [assets](assets.md), and lets technicians run a command on a computer from a ticket, with the output saved on the ticket.

**Who this is for:** administrators setting up the connection. Once it's set up, technicians use it from tickets without needing this page.

**Before you start:**

- You need to **install packs** (`pack:install`), **manage integrations** (`integration:manage`), **manage datasets** (`dataset:manage`) and **edit workflows** (`workflow:write`) to install the pack, and **manage connections** (`connection:manage`) to connect it. Owners and administrators have all of these.
- To turn computers into assets, the **Assets** module must be on, and you need to **set up assets** (`cmdb:configure`) for **Settings → Asset Sync**.
- Admin access to Automate, to create an integrator login.

## What the pack adds

The **ConnectWise Automate** pack (`huxley/cwautomate`) is published by Huxley in the community [pack registry](packs.md#integration-packs). It brings:

- **The `cwautomate` integration**, with three actions: list computers, run a command on a computer, and read a command's status and output.
- **The *Sync Automate computers* workflow** and the **Automate computers** dataset. Every hour, the workflow reads every computer from Automate into the dataset and runs your asset mappings on it.
- **The *Run a command on an Automate computer* workflow.** It runs a PowerShell (or cmd) command on a computer, waits up to two minutes, and, given a ticket, adds the output to it as an internal note.

## Set it up

1. **Create an integrator login in Automate.** Under **System → Integrator Logins**, make a login for Huxley with only the rights it needs.
2. **Get a ClientID** from the ConnectWise developer portal ([developer.connectwise.com/ClientID](https://developer.connectwise.com/ClientID)). Automate 2020 Patch 11 and later require one on every API call.
3. **Install the pack.** Go to **Engine → Integrations → Add Integration**, click **Review** on **ConnectWise Automate**, then **Install**. (Or upload the `.hxpack` under **Settings → Packs**; see [Install a pack](packs.md#install-a-pack).)
4. **Create the connection.** Open the **ConnectWise Automate** integration and, under **Connections**, fill in:
   - **Connection name:** anything you like, such as `Automate`. If you have more than one Automate connection, choose which one the pack uses in **Settings → Packs** (see [Connections a pack needs](packs.md#connections-a-pack-needs)).
   - **Organization:** your MSP.
   - **server:** your Automate host name, such as `automate.example.com`.
   - **Username** and **Password:** the integrator login's.
   - **Client ID:** your ConnectWise ClientID.

   Then click **Create Connection**. See [Connect an integration](integrations.md#connect-an-integration).

Huxley logs in with the integrator login when it needs to, reuses the session (about an hour) and sends the ClientID with every call.

<Screenshot alt="The ConnectWise Automate integration's Connections card with the new connection form filled in: Connection name 'Automate', Organization set to the MSP, server 'automate.example.com', Username, Password and Client ID fields, and the Create Connection button" />

## Turn computers into assets

1. **Run the sync once.** Go to **Engine → Workflows**, open *Sync Automate computers* (in the **Packs → ConnectWise Automate** folder), switch on its schedule trigger, publish, and run it once. It fills the **Automate computers** dataset.
2. **Tell Huxley which client is which.** On each client organization, add a [variable](workflows.md) named `automate_client_id` holding that client's ID in Automate.
3. **Add a mapping.** Go to **Settings → Asset Sync** and click **New Mapping**:
   - **Dataset:** *Automate computers*; **Source:** `automate`.
   - **Match existing assets by (in order):** **Id in the source** from the `id` column, then **Serial number** from `serial` (to pick up assets you entered by hand).
   - **Fill in from:** the name from `name`, the serial number from `serial`, and the manufacturer from `manufacturer`.
   - **Each asset belongs to:** **The organization whose variable matches a column**, with **Column** `client_id` and **Organization variable** `automate_client_id`.
   - Click **Save**.
4. Click **Preview** beside the mapping to check what it would do, then **Sync Now**.

From then on, each hourly sync updates the assets too. Computers whose client has no `automate_client_id` are skipped, and listed with the mapping's last result. Computers removed from Automate drop out of the dataset; their assets stay, for you to retire.

## Run a command from a ticket

Make *Run a command on an Automate computer* an [Action](forms.md) on tickets, so technicians can run a diagnostic from the ticket and keep the output there. You can also start it from another workflow, or by hand from **Engine → Workflows**.

It asks for:

- **Automate computer ID**
- **Command**
- **Run in PowerShell** (on by default; off runs it with cmd)
- **Ticket (to add the output to)**, optional

The command runs in `%WINDIR%\Temp` through Automate's shell command, as `powershell.exe -NonInteractive -Command …` or `cmd.exe /c …`. If it takes longer than two minutes, the run fails saying so, although Automate may still finish it. The workflow's outputs are the command's `status` and `output`.

<Video title="Running an Automate command from a ticket" summary="30–45s: on a ticket, choose the Run a command on an Automate computer action, enter the computer ID and a command such as ipconfig /all, submit, then show the internal note with the output on the ticket" />

## Technical details

**Actions:**

- `listComputers`: a page of computers, with `page`, `pagesize` (up to 1000), `condition` (such as `Type = 'Server'` or `(Client.Name like '%Acme%')`) and `orderby`.
- `runCommand`: queue a command on a computer.
- `getCommandResults`: read commands' status and output.

**Dataset columns:** `id`, `name`, `client_id`, `client_name`, `location`, `type` (Server or Workstation), `status`, `os`, `serial`, `manufacturer`, `domain`, `ip`, `mac`, `virtual` and `last_contact`. Each sync replaces the dataset's rows.

**Authentication** uses the integrator login through a token exchange (`POST /cwa/api/v1/apitoken`; see [Token exchange](integrations.md#connections-and-credentials)).

**How it was built.** Automate's API reference is behind ConnectWise's developer portal, so this integration follows the requests made by the widely used open-source AutomateAPI PowerShell module: `POST /cwa/api/v1/apitoken`, `GET /computers`, and `POST`/`GET /Computers/{id}/CommandExecute` (Automate's command 2). It's tested against a mock server, not a live Automate. If your server answers differently, [update the integration](integrations.md#update-an-integration) with your changes, and tell us so it can be fixed for everyone.
