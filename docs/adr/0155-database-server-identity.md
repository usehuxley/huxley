# ADR-155: Database connections signing in as the Huxley server's own cloud identity

- **Status:** Accepted
- **Date:** 2026-12-26
- **Extends:** ADR-143, ADR-140

## Context

Database connections (ADR-143) that sign in with AWS IAM (DynamoDB, RDS IAM tokens) or Microsoft Entra (Cosmos DB, Table Storage, Azure SQL, Azure Database for PostgreSQL or MySQL, Azure Cache for Redis) hold long-lived credentials: an access key, or an app's client secret. A self-hosted Huxley often already runs with a cloud identity of its own: an EC2 instance profile, an ECS task role, EKS IRSA or Pod Identity, an Azure managed identity, or AKS workload identity. Operators asked to use that identity instead, so that no key is stored in Huxley (sc-340).

But that identity belongs to the server, not to an organization. On a multi-tenant instance, a client organization that could pick "sign in as the server" would get whatever the server's role may do: other tenants' tables, or the operator's own data. Bedrock (ADR-140) already allows the server's AWS role for AI calls. It sits behind an operator switch and only for connections an MSP organization owns. Database access is more sensitive, so this needs a stricter rule.

## Decision

1. **The operator turns it on, per cloud, for named organizations.** `[engine.database_identity]` (`HUXLEY_ENGINE__DATABASE_IDENTITY__*`) has `aws` and `azure` (both `false` by default) and `orgs`, a list of organization IDs. An organization not on the list can't use it, and with an empty list nobody can, even with a cloud switched on. There is no wildcard and no "every MSP organization" default: the operator lists each one. These are server settings in the config file or environment. No API, UI or organization admin can change them, and that's what makes this a self-hosted feature.
2. **Each connection opts in.** A connection's setting `identity: server` (the only value) asks for it. Without that setting, nothing changes: the connection signs in with what it stores. A connection that opts in ignores any stored login.
3. **The connection's owner is checked, at run time.** Each time a step resolves its database connection, the engine checks that the cloud the sign-in needs is switched on and that the organization that **owns the connection** is listed. A failure gives the step `kind: connection` with the reason. A client organization reaches the server's identity only through a connection that a listed organization made and shared with it, so the listed organization decides who gets it. A connection a client makes for itself can't use it unless the operator lists that client too. Checking at run time, not only when the connection is saved, means removing an organization from the list (or switching a cloud off) takes effect at once.
4. **Only where it fits.** DynamoDB (in place of the access key) and `auth: iam` use the AWS role. An assumed `role_arn` is assumed with the server's role. `auth: entra` uses the managed identity, for the service's scope. Any other combination (an account key, a SAS token, a password) fails with `kind: connection`.
5. **Where the credentials come from.** AWS: the code Bedrock already uses (`huxley_ai::aws`), in the SDKs' order: IRSA (`AssumeRoleWithWebIdentity` through the egress client), the ECS or Pod Identity container endpoint, then IMDSv2. Static `AWS_ACCESS_KEY_ID` environment keys are never used. Azure, in the SDKs' order:
   - AKS workload identity: `AZURE_FEDERATED_TOKEN_FILE`, `AZURE_CLIENT_ID` and `AZURE_TENANT_ID`, with a client assertion sent to Entra through the egress client.
   - App Service: `IDENTITY_ENDPOINT` (loopback or link-local only) with `IDENTITY_HEADER`.
   - The instance metadata service, with `Metadata: true` and `AZURE_CLIENT_ID` for a user-assigned identity. Which identity is used is the operator's choice, never a connection's.

   The metadata endpoints are reached by a client of their own: no proxy, no redirects, 3-second timeouts, and only those fixed addresses. The egress policy still blocks them for workflows. Tokens are cached like Entra app tokens, and AWS credentials like Bedrock's.
6. **Audited.** Each use writes `database.server_identity_used`, with the organization the step runs for, the connection as its target, and details `{cloud, database, connection, connection_org, run_id}`. To keep the log readable, it's written at most once an hour per connection and organization in each process. Saving a connection with `identity: server` is audited as any connection change is.

## Consequences

- A self-hosted single-MSP install can sign in to its own cloud databases without storing keys: list the MSP organization, opt the connection in, and share it with clients.
- A listed organization's admins can point a connection at anything the server's role can reach. The operator should give the role (or managed identity) only the database rights that organization's workflows need. The docs say so beside the setting.
- Real AWS and Azure identity can't be exercised in CI. The tests stand in fake metadata endpoints and stores, and check: off by default; refused for an unlisted owner; refused where the identity doesn't fit; IMDSv2's session token first; the signed request and the bearer token; and the audit throttling.
