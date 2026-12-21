# Scripts and runners

Scripts let a workflow run your own PowerShell, Python or JavaScript, for jobs no ready-made step covers. You keep them in the **script library**, and a workflow's **Run script** step runs one. Scripts don't run on the Huxley server itself: they run on **script runners**, separate machines that run each script in its own locked-down sandbox.

**Who this is for:** automation builders who write scripts (the first half of this page), and the people running the Huxley server who set up runners ([Set up script runners](#set-up-script-runners) onwards).

**Before you start:**

- To see scripts you need permission to view scripts in the library (`script:read`). To add or change them you need permission to add scripts to the library and change them (`script:manage`).
- To set up or revoke runners you need permission to enrol, register and revoke script runners (`platform:runners:manage`). It's an instance permission; owners and administrators have it.
- A script only runs once at least one runner is enrolled and online. Ask whoever runs your Huxley server if none is set up.

## How scripts work

- **Languages.** **PowerShell 7**, **Python 3** and **JavaScript (Node.js)**.
- **Parameters.** Each script describes what it takes as a parameters schema. A **Run script** step shows those parameters as a form, so whoever builds the workflow fills them in without reading the code.
- **Drafts and versions.** Like workflows and forms, a script has a **draft** you edit and numbered **published versions**. Steps always run the published version, so editing the draft never breaks a running workflow.
- **Sharing.** A script belongs to an organization and is shared with the organizations below it.
- **The sandbox.** Every run gets a fresh, isolated container with no access to anything except the internet, through a filtered proxy. Credentials you pass it are scrubbed from its output. See [The sandbox](#the-sandbox).

## Create a script

1. Go to **Engine → Scripts** and click **New Script**.
2. Type a **Name**. The **Key** is made from it; workflows refer to the script by its key.
3. Pick the **Language**, and the **Organization** that owns it if you work in several.
4. Optionally pick a **Project** (see [Engine projects](engine-projects.md)).
5. Click **Create**. The script opens in its editor.

<Screenshot alt="Engine → Scripts list with the Language and Status filters, rows showing each script's Language, Version and Updated columns, and the New Script button at the top right" />

## Write and publish a script

The editor has the code on the left and a side panel on the right.

1. With **Source** selected (top right), write the script. The editor highlights the language and completes the parameters as the script receives them.
2. Click **Parameters** to describe what the script takes, as a JSON Schema (see [Parameters](#parameters)). The side panel's **What a Step Asks For** shows the form a step will display, as you type.
3. Click **Save Draft** (or press `Ctrl+S`). Saving doesn't change what steps run.
4. Click **Publish v**_n_, optionally add **Release notes**, and click **Publish Version** _n_. From now on, **Run script** steps run this version.

The header shows the language, **Version** _n_ **published** or **Not published**, and **Draft not published** when you have saved changes that aren't live yet. **Versions** opens earlier versions read-only. The side panel's **In Workflows** shows the YAML for a step that runs it.

To rename the script or change its description, click the pencil by its name, or **Edit Name and Description** in the side panel. That changes at once, without a new version.

<Screenshot alt="The script editor: a PowerShell script in the code editor, the Source and Parameters switch, Tags, Versions, Save Draft and Publish buttons in the header, and the side panel showing About, What a step asks for (a two-field form) and In workflows" />

## Run a script from a workflow

1. Open the workflow in the visual editor and add a **Run script** step.
2. Pick the script. Its parameters appear as fields; fill them in with values or [expressions](expressions.md).
3. Save and test the workflow. The run page streams the script's output while it runs.

See [Workflows](workflows.md) for the step's other settings, such as passing credentials to it.

Scripts can also run on devices with the Huxley Agent, after they're approved: see [Huxley Agent](agents.md).

## Archive or delete a script

In the editor's **…** menu (or the script's row menu on the list), **Archive** freezes it: its draft can't be saved or published until you **Restore** it. Archived scripts are listed under the **Archived** status filter. **Delete…** removes the script and all its versions. Huxley won't delete a script while an active workflow runs it: the confirmation lists those workflows. Scripts installed from built-in packs can't be deleted.

## Writing scripts

### Parameters

The parameters are a JSON Schema object, for example:

```json
{
  "type": "object",
  "properties": {
    "name": { "type": "string", "title": "Name" },
    "days": { "type": "integer", "title": "Days", "default": 30 }
  },
  "required": ["name"]
}
```

### What each language gets

- **PowerShell** gets its parameters as `param(...)` arguments, such as `$Name`. Its pipeline output is its result.
- **Python** gets them as the `inputs` dict (`inputs["name"]`) and sets `result`.
- **JavaScript** runs with Node.js 26 as an ES module. It can `export default` its result, or an `async` function of the inputs, or set `globalThis.result`:

  ```js
  export default async ({ name }) => ({ greeting: `Hi ${name}` });
  ```

  `fetch` works through the egress proxy. Scripts can't start other processes, and may read only their own files.

A step's `env` and `connections` arrive as environment variables (see [Credentials](#credentials)).

### Reaching the internet

Scripts reach the internet only through the runner's egress proxy, which only allows public addresses by default. `HTTP_PROXY` and `HTTPS_PROXY` are set, so `Invoke-RestMethod`, the Microsoft Graph modules, `urllib`, `requests` and `fetch` work without changes. Only HTTP and HTTPS work: no raw sockets, LDAP or SMB. To work inside a client's network, use an integration with a presence there, or the [Huxley Agent](agents.md).

### Output and logs

Output (stdout and stderr, up to 64 KB) is streamed to the run page about every second while the script runs, and the whole log replaces it when the script finishes. A failed step's error includes the last 4 KB. Every line is scrubbed of secrets by the runner, and again by Huxley.

## Set up script runners

This section is for the people running the Huxley server.

A runner connects to Huxley's **runner gateway**, a separate gRPC listener on its own port, with a client certificate. It asks the gateway for work, runs each script in a fresh **rootless Podman** container (or, on Kubernetes, a Job), and reports the result.

### 1. Turn on the gateway

Set these on the instance serving the API (see [Configuration](configuration.md)):

- `runners.bind`: where the gateway listens, for example `HUXLEY_RUNNERS__BIND=0.0.0.0:8443`
- `runners.hosts`: the names runners use to reach it
- `runners.public_url`: the address runners connect to, for example `https://runners.example.com:8443`

TLS ends at the gateway, so if you need a load balancer, use a TCP (not HTTP) one.

### 2. Create an enrolment token

1. Go to **Settings → Script Runners** (under **Platform**).
2. Under **Enrol a Runner**, type a **Runner name** (lowercase letters, digits, dots and hyphens) and click **Create Token**.
3. Copy the token and the commands shown under **On the runner's host**. The token is shown once, works once and lasts 24 hours.

<Screenshot alt="Settings → Script Runners: the Runners card listing two runners with their Enrolled badge, last seen time, languages and certificate expiry, each with a Revoke button, and below it the Enrol a runner card showing a new token" />

### 3. Start the runner

On a Linux host with rootless Podman:

```sh
huxley runner enroll --server https://huxley.example.com --token hxr_…
huxley runner run
```

Or as a container. `ghcr.io/usehuxley/runner` has rootless Podman built in. Give it what nested rootless Podman needs, and **never** a Docker or Podman socket:

```sh
docker run --rm -v runner-state:/var/lib/huxley-runner \
  ghcr.io/usehuxley/runner enroll --server https://huxley.example.com --token hxr_…

docker run -d --name huxley-runner \
  --device /dev/fuse --security-opt label=disable \
  -v runner-state:/var/lib/huxley-runner \
  -v runner-images:/home/podman/.local/share/containers \
  ghcr.io/usehuxley/runner run --pull-images
```

In the reference Docker Compose deployment, the runner is the `runner` profile: enrol it with `docker compose run --rm runner enroll --server http://huxley:8080 --token hxr_…`, then start it with `docker compose --profile runner up -d`.

The runner appears under **Runners** in **Settings → Script Runners**, with when it was last seen and the languages it offers.

<Video title="Enrolling a script runner" summary="45–60s: Settings → Script Runners, create a token, run the enroll and run commands on a Linux host, see the runner appear with its languages, then run a workflow with a Run script step" />

### Revoke a runner

Click **Revoke** next to it. The gateway checks the runner on every call, so it's refused from its next call, even though its certificate hasn't expired.

## Technical details

### Enrolment and certificates

`enroll` makes the runner's own key and sends only a certificate request. It stores the key, the certificate (valid 7 days), the CA and the gateway address in `--state` (default `/var/lib/huxley-runner`), readable only by the runner's user. `run` sends a heartbeat every 30 seconds and renews the certificate when less than two days are left.

With `--server` and `--token`, `run` enrols on first start (used on Kubernetes, from a Secret) and ignores them once enrolled.

### The sandbox

Each script runs in its own container, removed afterwards, with:

- **no network of its own** (`--network=none`): HTTP(S) goes through the egress proxy, and nothing else gets out
- a **read-only root filesystem**, plus a 64 MB `/tmp`
- **no capabilities**, `no-new-privileges`, and the unprivileged user `65534`
- limits of **512 MB memory and 1 CPU** by default (`--memory`, `--cpus`), and 256 processes
- the step's **timeout**, after which the container is killed

JavaScript also runs under Node's permission model: it can read only the job's files, write only its result, and make network calls, with no subprocesses.

The runner never pulls images while running scripts. Pull them yourself, or start it with `--pull-images`:

```sh
podman pull mcr.microsoft.com/powershell:7.5-alpine-3.20
podman pull docker.io/library/python:3.13-alpine
podman pull docker.io/library/node:26.13.1-alpine
```

It only offers the languages whose images are present.

### Runner options

| Option | Effect |
|---|---|
| `--state` | Where the key, certificate and CA are kept (default `/var/lib/huxley-runner`) |
| `--concurrency` | Scripts run at once (default 2) |
| `--memory`, `--cpus` | Limits per script container (default `512m`, `1`) |
| `--pwsh-image`, `--python-image`, `--node-image` | Other images, for example with your modules preinstalled |
| `--pull-images` | Pull the script images when starting |
| `--no-network` | No egress at all |
| `--egress-allow-private` | Allow private addresses, such as an internal API. Link-local stays blocked. |
| `--egress-private-host` | Host names that may resolve to private addresses, for example `*.corp.example`. Repeatable. |
| `--egress-denied-host` | Host names scripts may never reach |
| `--sandbox kubernetes` | Run scripts as Kubernetes Jobs (below) |

### The egress proxy

The proxy applies the same policy as HTTP steps:

- **Public addresses only**, by default.
- **The proxy resolves names itself** and connects only to checked addresses, so DNS rebinding gets nowhere.
- **Link-local addresses** (cloud metadata such as `169.254.169.254`) are never reachable.

The container has no network interface besides loopback. The proxy is a Unix socket mounted into it, and a relay in the script's wrapper listens on `127.0.0.1:3128`, where `HTTP_PROXY` and `HTTPS_PROXY` point.

### Kubernetes Jobs

With `--sandbox kubernetes`, each script runs as a Job in the runner's namespace instead of a Podman container.

- **The pod is confined like the Podman sandbox:** non-root, a read-only root, no capabilities, no service account token, CPU and memory limits, and the step's timeout as its deadline. `--k8s-runtime-class gvisor` adds gVisor where the cluster has it.
- **Inputs and secrets** travel in a Secret that lives only as long as the Job.
- **Egress:** a NetworkPolicy lets script pods reach only the egress proxy Deployment (`huxley runner egress-proxy`, with the same policy and options as above). The runner won't start without that policy, and each script waits until it's in force for its pod. **Your cluster's network plugin must enforce NetworkPolicy.**

`deploy/kubernetes` sets it all up in the `huxley-scripts` namespace, and the runner enrols itself on first start:

```sh
kubectl create namespace huxley-scripts
kubectl create secret generic huxley-runner-enrolment -n huxley-scripts \
  --from-literal=server=https://huxley.example.com --from-literal=token=hxr_…
kubectl apply -k deploy/kubernetes
```

A runner outside the cluster can use it too, with a kubeconfig and `--k8s-namespace`. See [Kubernetes](kubernetes.md).

### Credentials

A step's `env` and `connections` arrive as environment variables. Connection tokens are fetched when the runner claims the task, so they're fresh.

- They're stored encrypted until the task is claimed.
- Podman takes their values from its own environment, never from a command line.
- The runner scrubs every secret value and credential from the output, error and logs it reports, and Huxley scrubs them again when it records the report.

### Certificate authority rotation

Huxley's runner CA lasts two years and rotates by itself after one. Nothing needs doing:

- A new CA issues runner certificates from then on. The old one stays trusted for another year.
- Runners renew their 7-day certificates as they go, and each renewal brings the current bundle of trusted CAs, saved as `ca.pem` in the runner's state folder.
- The gateway keeps its own certificate from the old CA until 120 days before the old one stops being trusted, then switches, without a restart.

A runner that's been offline for most of a year, and so missed the new CA, can't verify the gateway after the switch: enrol it again.

```sh
huxley admin runner-ca                     # the CAs, and until when each is trusted
huxley admin runner-ca --pem               # the trusted CAs as a PEM bundle
huxley admin rotate-runner-ca              # rotate now (the old CA stays trusted a year)
huxley admin rotate-runner-ca --retire-previous   # stop trusting the old CAs at once
```

Use `--retire-previous` if a CA key may have leaked. Every runner Huxley enrolled must then enrol again.

### Use your own CA

Set `HUXLEY_RUNNERS__CLIENT_CA_FILE` (or `runners.client_ca_file` in `huxley.toml`) to the path of your CA's PEM bundle. Then, under **Settings → Script Runners → Use Your Own CA**, type each runner's **Certificate common name** and click **Register**. Your CA issues and renews those certificates; Huxley only checks that the name is registered and not revoked. These runners trust the gateway through a copy of Huxley's CA bundle, so refresh it from `huxley admin runner-ca --pem` after a rotation.

### Script API

| | |
|---|---|
| `PATCH /api/v1/scripts/{id}` | Rename or describe a script (no new version) |
| `DELETE /api/v1/scripts/{id}` | Delete; `409` with `usedBy` while an active workflow runs it |

See the [API reference](https://docs.usehuxley.io/api/reference/) for the rest.
