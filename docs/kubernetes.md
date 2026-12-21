# Kubernetes

This page explains how to run Huxley on Kubernetes with the Helm chart in [`deploy/helm/huxley`](https://github.com/usehuxley/huxley/tree/main/deploy/helm/huxley), and how to scale it. For a single server, the [Docker Compose install](installation.md#with-docker-compose) is simpler.

**Who this is for:** people running the Huxley server on Kubernetes.

**Before you start:**

- Kubernetes 1.27 or later, Helm 3, and an ingress controller.
- PostgreSQL 16 or later, managed or your own, with the `ltree`, `pgcrypto` and `pg_trgm` extensions available. The database user owns Huxley's schema and needs `CREATEROLE`: migrations create Huxley's own roles.
- Shared file storage: an S3 or Azure Blob bucket, or a ReadWriteMany volume.
- Container images. None are published yet: build `huxley`, `web` and `portal` from `docker/` and push them to your registry (see [Build the images](#build-the-images)).
- DNS names for the staff app and the client portal.

## What the chart runs

| Part | What it runs |
|---|---|
| **API** | `huxley serve --roles api`: the REST API, SCIM, MCP, webhooks, and the script runner gateway. It scales on CPU when `api.autoscaling.enabled` is set. |
| **Worker pools** | `--roles worker`, one Deployment per pool. Each pool takes only its job kinds; see [Worker pools](#worker-pools). |
| **Scheduler** | `--roles scheduler`: timers, schedules, retention, update checks, audit sealing and streaming. Safe to run two. |
| **Web, Portal** | The staff app and the client portal |
| **Migrations** | A Job that runs before every install and upgrade |
| **PgBouncer** | Optional: transaction pooling between Huxley and PostgreSQL |
| **ClamAV** | Optional: malware scanning of uploads |
| **Agent gateway** | Optional: where [Huxley agents](agents.md) on devices connect |

Every Huxley process is the same image with a different role. Pods run as non-root with a read-only root filesystem.

## Install the chart

### Build the images

```sh
REGISTRY=registry.example.com/huxley
docker build -f docker/huxley.Dockerfile -t $REGISTRY/huxley:0.1.0 .
docker build -f docker/frontend.Dockerfile --build-arg APP=web -t $REGISTRY/web:0.1.0 .
docker build -f docker/frontend.Dockerfile --build-arg APP=portal -t $REGISTRY/portal:0.1.0 .
docker push $REGISTRY/huxley:0.1.0 && docker push $REGISTRY/web:0.1.0 && docker push $REGISTRY/portal:0.1.0
```

Run these from the repository root. The tag defaults to the chart's `appVersion` (`0.1.0`); set `image.tag` to use another.

### Install

1. Create the namespace and the secrets: the database password, the key-encryption key, and the storage credentials.

   ```sh
   kubectl create namespace huxley
   kubectl -n huxley create secret generic huxley-db --from-literal=password='…'
   kubectl -n huxley create secret generic huxley-kek --from-literal=kek="$(openssl rand -base64 32)"
   kubectl -n huxley create secret generic huxley-storage \
     --from-literal=HUXLEY_STORAGE__OPTIONS__AWS_ACCESS_KEY_ID='…' \
     --from-literal=HUXLEY_STORAGE__OPTIONS__AWS_SECRET_ACCESS_KEY='…' \
     --from-literal=HUXLEY_STORAGE__OPTIONS__AWS_REGION='us-east-1'
   ```

   The database password must be URL-safe, or percent-encoded.

2. **Back up the key-encryption key** now, apart from the database backups. Without it, encrypted secrets can't be recovered:

   ```sh
   kubectl -n huxley get secret huxley-kek -o jsonpath='{.data.kek}' | base64 -d
   ```

3. Write a values file, `my-values.yaml`:

   ```yaml
   image:
     registry: registry.example.com/huxley
   host: huxley.example.com
   portalHost: support.example.com
   database:
     host: postgres.example.internal
     existingSecret: huxley-db
   kek:
     existingSecret: huxley-kek
   storage:
     url: s3://huxley-objects
     optionsSecret: huxley-storage
   ingress:
     className: nginx
     tls:
       - { secretName: huxley-tls, hosts: [huxley.example.com, support.example.com] }
   ```

4. Install:

   ```sh
   helm install huxley deploy/helm/huxley -n huxley -f my-values.yaml
   ```

5. Once the API is ready, set up the instance once. The chart prints this command after installing:

   ```sh
   kubectl -n huxley exec deploy/huxley-api -- \
     huxley admin bootstrap --email you@example.com --name "Your Name" --preset service-desk
   ```

   It prints a generated password for the first user. Sign in at your `host` and complete the [setup wizard](installation.md#complete-the-setup-wizard).

`values.yaml` in the chart documents every value. Any server setting without a value of its own can be set with `extraEnv` or `extraEnvFrom` (see [Configuration](configuration.md)).

### Choose shared storage

Attachments and large workflow data must be shared between pods. Set one of:

- **`storage.url`:** an `s3://` or `az://` bucket. Its credentials go in the Secret named by `storage.optionsSecret`, as `HUXLEY_STORAGE__OPTIONS__<NAME>` keys (as above). With a cloud role or workload identity, you may need none.
- **`storage.persistence.enabled: true`:** a ReadWriteMany volume mounted by every Huxley pod (`storage.persistence.storageClass`, `size`, or `existingClaim`).

## Worker pools

The workflow engine has three kinds of job:

- **`step`** runs one step. It's often a call to the outside world: HTTP, AI, scripts.
- **`advance`** walks a run forward. It's quick bookkeeping.
- **`deadline`** enforces a run's timeout.

The chart starts two pools by default. **steps** takes `step` jobs. **runs** takes `advance` and `deadline` jobs. Slow integrations then can't hold up runs moving forward, and each pool scales on its own. Each pool sets how many jobs a process runs at once (`concurrency`). A pool with no kinds listed takes every kind.

```yaml
workers:
  pools:
    - { name: steps, kinds: [step], concurrency: 16, replicas: 2, minReplicas: 1, maxReplicas: 20 }
    - { name: runs, kinds: [advance, deadline], concurrency: 16, replicas: 1, minReplicas: 1, maxReplicas: 6 }
```

Outside the chart, the same settings are `HUXLEY_ENGINE__KINDS` (for example `[step]`) and `HUXLEY_ENGINE__CONCURRENCY`.

### Autoscale worker pools with KEDA

With [KEDA](https://keda.sh) installed, `keda.enabled: true` scales each pool between `minReplicas` and `maxReplicas` on its backlog: the pool's due and running jobs, counted in PostgreSQL. The target is one process per `concurrency` jobs. Pools never scale to zero, so timers and schedules keep running. KEDA reads PostgreSQL with the database user and password from `database.existingSecret`. `keda.pollingInterval` (15 seconds) and `keda.cooldownPeriod` (300 seconds) tune it.

## PgBouncer

Every Huxley process keeps up to `database.maxConnections` connections, 20 by default. Many pods can outgrow PostgreSQL's connection limit. `pgbouncer.enabled: true` puts PgBouncer in transaction mode in between, so many client connections share a few server connections (`pgbouncer.poolSize` per replica).

Two things don't go through it:

- **LISTEN connections** (real-time updates and waking workers), **migrations** and **admin commands** go straight to PostgreSQL. The chart sets `HUXLEY_DATABASE__DIRECT_URL` for them.
- **Session settings.** Huxley runs as the restricted `huxley_app` role under row-level security. Behind transaction pooling, PgBouncer switches role on each server connection itself (`connect_query`) and applies the statement timeout. With `HUXLEY_DATABASE__POOLED` set (the chart sets it), Huxley checks at start that its connections really run as `huxley_app`, and refuses to start if they don't.

To use your own pooler (RDS Proxy, Azure's built-in PgBouncer, or PgBouncer you run yourself):

1. Set `HUXLEY_DATABASE__URL` to the pooler, `HUXLEY_DATABASE__DIRECT_URL` to PostgreSQL, and `HUXLEY_DATABASE__POOLED=true`.
2. Make the pooler run `SET ROLE huxley_app` and set the statement timeout on its server connections.
3. Use PgBouncer 1.21 or later, or another pooler that supports prepared statements in transaction mode.

## Malware scanning

To scan uploads with ClamAV running in the cluster:

```yaml
scan:
  provider: clamav
  clamav:
    deploy: true
```

That runs one ClamAV pod (`clamav/clamav`), non-root with a read-only root filesystem, plus a Service the Huxley pods reach it on. It starts from the image's signatures, and `freshclam` then keeps them updated, so it needs outbound access to ClamAV's mirrors. It holds about 1.2 GB of signatures in memory, and briefly twice that while it reloads updates. The default request and limit allow for this (`scan.clamav.resources`). While it restarts, uploads wait for their scan.

- **A clamd you already run:** set `scan.clamav.address` (for example `tcp://clamav.security:3310`) and leave `deploy` off.
- **MetaDefender:** set `provider: metadefender` and `scan.metadefender.url`. For MetaDefender Cloud, also set `scan.metadefender.apiKeySecret`: a Secret holding the key, under `api-key` by default. For Core, `scan.metadefender.rule` picks the workflow rule.

Quote `"off"` if you set `scan.provider` back: YAML reads a bare `off` as `false`. See [Malware scanning](attachment-scanning.md) for what happens to files while they wait, and when one is quarantined.

## Behind a CDN

Set `clientIp.header` (for example `CF-Connecting-IP`), or `clientIp.proxyHops: 2` if your ingress appends to `X-Forwarded-For`. Then follow [Behind a CDN](operations.md#behind-a-cdn): lock the origin to the CDN, bypass the cache for dynamic paths, and mind the timeouts.

## Read replicas

`database.readReplicaHost` sends reporting queries (dashboards, analytics) to a replica, using the same user and password.

## Custom CSS

`customCss.staff` and `customCss.portal` hold stylesheets (the CSS itself, not a path) that the staff app and the portal load after their theme. The chart puts them in a ConfigMap and points the server at them. They're unsupported and limited to 256 KB each; see [Custom CSS](theming.md#custom-css).

## The Huxley agent

`agents.enabled: true` turns the [Huxley agent](agents.md) on. The chart then runs the agent gateway as its own Deployment with its own database login (a post-install Job creates it), behind a TCP load balancer on port 8444. Set `agents.gateway.hosts` to the names devices use, and `agents.gateway.database.existingSecret` to a Secret with the login's password. To serve agent updates, set `agents.gateway.updates.enabled` and give the release repository's volume as `agents.gateway.updates.existingClaim` (a PersistentVolumeClaim) or `agents.gateway.updates.volume` (any volume source); it's mounted read-only. See [The Huxley agent](agents.md) for the rest.

## Script runners

Script runners are deployed separately. [`deploy/kubernetes`](https://github.com/usehuxley/huxley/tree/main/deploy/kubernetes) has a Kustomize setup that runs one in its own namespace, with scripts in Kubernetes Jobs behind a network policy and an egress proxy. See [Scripts and runners](runners.md).

## Upgrading

1. Back up first: see [Backup and restore](backup.md).
2. Build and push the new version's images, and set `image.tag` (or update the chart, whose `appVersion` is the default tag).
3. Upgrade:

   ```sh
   helm upgrade huxley deploy/helm/huxley -n huxley -f my-values.yaml
   ```

`helm upgrade` runs migrations first, in the Job, then rolls the Deployments. Migrations are written to be safe while the previous version still runs.
