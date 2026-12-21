# Cloud templates

This page explains how to deploy Huxley on AWS, Azure or DigitalOcean with the Terraform templates in [`deploy/terraform`](https://github.com/usehuxley/huxley/tree/main/deploy/terraform). Each template builds a production-shaped Huxley on that cloud's managed services.

**Who this is for:** people running the Huxley server in a public cloud.

| | Runs on | Database | Files | Key-encryption key | In front |
|---|---|---|---|---|---|
| **AWS** (`aws/`) | ECS Fargate | RDS for PostgreSQL (Multi-AZ) | S3 | AWS KMS | Application Load Balancer, optionally CloudFront |
| **Azure** (`azure/`) | Container Apps | PostgreSQL Flexible Server (zone-redundant, private) | Blob Storage | Key Vault (HSM-backed) | A router app, then Container Apps ingress |
| **DigitalOcean** (`digitalocean/`) | App Platform, or one Droplet | Managed PostgreSQL | Spaces | An encrypted app secret | App Platform's edge |

On Kubernetes (EKS, AKS, DOKS), use the [Helm chart](kubernetes.md) instead.

Every template:

- **Runs worker pools by job class.** A `steps` pool handles calls to the outside world, and a `runs` pool handles bookkeeping. On Azure each pool scales on its own backlog; elsewhere they have fixed counts.
- **Keeps secrets out of the configuration.** The database password comes from the cloud's secret store, and the key-encryption key from its key service where there is one.
- **Routes like the Compose Caddyfile.** The API, webhook, SCIM, MCP and OAuth paths go to the API, the rest of the staff host to the web app, and the portal host to the portal.
- **Sets the client address correctly** for its edge, so rate limits and the audit log see real users.
- **Applies migrations at start** (`HUXLEY_MIGRATE_ON_START`). Processes starting together take turns.

## Before you start

- **Terraform** and the cloud's CLI, signed in (`aws`, `az` or `doctl`).
- **Images.** None are published yet. Build `huxley`, `web` and `portal` from `docker/` (see [Build the images](kubernetes.md#build-the-images)) and push them to the cloud's registry (ECR, ACR or DOCR).
- **Two host names:** one for the staff app and API, one for the client portal.
- **TLS:**
  - **AWS:** an ACM certificate covering both names; for CloudFront, one in us-east-1 as well.
  - **Azure:** you add both names as custom domains with managed certificates on the router app, after the first apply.
  - **DigitalOcean:** App Platform issues certificates. The Droplet uses Caddy.

## Deploy a template

1. Copy the example variables and edit them:

   ```sh
   cd deploy/terraform/aws        # or azure, digitalocean
   cp terraform.tfvars.example terraform.tfvars
   ```

   Each folder's `README.md` and `variables.tf` describe the variables.

2. Create everything:

   ```sh
   terraform init
   terraform apply
   ```

3. Point DNS at Huxley. On AWS and DigitalOcean, the `dns` output gives the names and their target. On Azure, CNAME both names to the `router_fqdn` output, then [add the custom domains](#add-the-custom-domains).

4. Once the API is healthy, run the command in the `bootstrap` output:

   ```sh
   terraform output -raw bootstrap
   ```

   Edit the email and name in it first. It sets the instance up and prints the first user's password.

   On DigitalOcean App Platform the output is a few commands instead: the server image has no shell, so App Platform's console can't run Huxley's admin commands. You run the setup from your own machine with Docker and `doctl`. The commands let your address reach the database, run `huxley admin bootstrap` with the app's database login (the `database_url` output) and key, then shut your address out again. Fill in your public IP address first, and for DigitalOcean Container Registry your registry's name.

5. Sign in at your staff host name and complete the [setup wizard](installation.md#complete-the-setup-wizard).

## AWS

- **Network:** a VPC across two availability zones. The load balancer sits in the public subnets; tasks and the database are in private subnets behind one NAT gateway. S3 traffic stays inside AWS.
- **Key-encryption key:** a KMS key with rotation on. Its policy lets only the task role use it, and only with Huxley's encryption context (`huxley=data-key`). The `kms_key_arn` output names it: don't delete it.
- **Database:** RDS manages the database password in Secrets Manager, and rotates it. ECS hands it to Huxley as `PGPASSWORD`.
- **Getting a shell:** `aws ecs execute-command` reaches the API task. The `bootstrap` output uses it.
- **Logs** go to CloudWatch, in the group the `logs` output names.
- **CloudFront** (`cloudfront = { enabled = true }`):
  - It caches only built files (`/_app/immutable/*`).
  - The load balancer then answers only requests that carry CloudFront's secret header, so nobody can go around the CDN.
  - The client address is read two hops back.

## Azure

- **The router:** a small Caddy app is the only public ingress. Container Apps can't route by path between apps, so the router does it, and sets the client address in a header it controls.
- **Database:** PostgreSQL is VNet-integrated with no public access, and allows the extensions Huxley needs.
- **Identity:** the apps use a user-assigned managed identity for Blob Storage (shared-key access is off), for wrapping keys with Key Vault, and for pulling from ACR.
- **Worker scaling:** worker pools scale with Container Apps' built-in KEDA PostgreSQL scaler, using the same query as the Helm chart.

### Add the custom domains

For each of `host` and `portal_host`:

1. Create the CNAME to `router_fqdn`, and an `asuid.<name>` TXT record with the `domain_verification_id` output.
2. Add and bind the name on the router app:

   ```sh
   az containerapp hostname add  -g <rg> -n <name>-router --hostname huxley.example.com
   az containerapp hostname bind -g <rg> -n <name>-router --hostname huxley.example.com \
     --environment cae-<name> --validation-method CNAME
   ```

   `<rg>` is the `resource_group` output, and `<name>` the template's `name` variable.

## DigitalOcean

Choose a shape with the `shape` variable.

- **`shape = "app_platform"`** (the default):
  - App Platform runs the API, the worker pools, the scheduler, and the web and portal apps. It routes by host and path.
  - Managed PostgreSQL only accepts connections from the app.
  - Spaces holds files, through a key limited to its bucket.
  - The client address comes from App Platform's `DO-Connecting-IP` header.
  - DigitalOcean has no key management service, so the key-encryption key is a generated, encrypted app secret. Back it up with `terraform output -raw kek`, or configure `crypto.vault` to use a Vault server instead.
- **`shape = "droplet"`:** one Ubuntu Droplet runs the [Compose deployment](installation.md#with-docker-compose), with backups on and a firewall that opens 80 and 443 (and SSH from the addresses you list). Until images are published it builds from source, so it needs about 8 GB of memory. It's for small installs. Back up the key in `/opt/huxley/deploy/compose/secrets/kek` on the Droplet.

## After the first apply

- **Email:** the setup wizard asks how to send email (SMTP or Microsoft 365) when the first owner signs in. See [Email](operations.md#email).
- **Behind a CDN:** see [Behind a CDN](operations.md#behind-a-cdn). The AWS template has CloudFront built in.
- **Telemetry:** set the `otlp_endpoint` variable to send telemetry to a collector. See [Observability](observability.md).
- **Key-encryption key:** it's in the cloud's key service (or the DigitalOcean secret). Keep track of it alongside the database's backups, because encrypted data can't be recovered without it. See [Protecting secrets](operations.md#protecting-secrets) and [Backup and restore](backup.md).

## From a marketplace image

Huxley isn't listed on any cloud marketplace yet. Once it is, a server made from its image starts with Docker, the Compose deployment and its images in place, and secrets unique to that server. To set one up:

1. Point DNS for the staff app and the portal at the server.
2. Sign in over SSH as root and run `huxley-setup`. It asks for the domains, your first user and the modules, then starts Huxley.
3. Back up `/opt/huxley/deploy/compose/secrets/kek` straight away (see [Backup and restore](backup.md)).
4. Sign in and complete the [setup wizard](installation.md#complete-the-setup-wizard), which asks how to send email.

The images are built from [`deploy/marketplace`](https://github.com/usehuxley/huxley/tree/main/deploy/marketplace).
