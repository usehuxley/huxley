# ADR-143: External databases: SQL, NoSQL and Redis as integrations, with parameterized steps

- **Status:** Accepted
- **Date:** 2026-12-24

## Context

The product owner asked (sc-305) for the engine to connect to external databases and act on them:

- **SQL:** Microsoft SQL Server (and Azure SQL), PostgreSQL, MySQL and MariaDB, and their AWS variants (RDS, Aurora).
- **NoSQL:** MongoDB, Azure Cosmos DB, the AWS variants (DynamoDB, DocumentDB) and Azure Table storage.
- **Caching:** Redis and Valkey.

Today a workflow reaches other systems over HTTP only: `http.request`, `graphql.request`, `integration.action` (an imported API through a **connection**), `mcp.call` (ADR-137) and the AI steps (ADR-140). A database needs what a connection gives (a place for credentials sealed with the organization's data key, per-client or shared credentials, pack bindings, the Integrations page) but speaks its own wire protocol, so it can't go through the egress HTTP client.

Many MSP databases sit on client networks, reachable only from inside. This ADR covers connections made **from the Huxley server**, under the egress policy. Routing through an agent at the client's site is described at the end as a follow-up.

## Decision

### 1. A database is an integration (`source_format: database`)

As for MCP servers and AI providers, a database is an **integration** whose source document is a database document. Its versions carry `source_format: database`, and its `Definition` gains one optional field, `database` (the engine and its options). It has one server (the database's URL, without credentials), one auth scheme chosen by the engine, and **no actions**.

```yaml
database:
  engine: postgres                       # see the table below
  title: Acme ERP
  description: The ERP's reporting replica
  url: postgres://{host}:5432/erp        # no credentials; {variables} as for API servers
  variables: { host: { default: erp.acme.example } }
  tls: { mode: verify, ca: "-----BEGIN CERTIFICATE-----…" }   # optional
  read_only: true                        # optional, default false
  limits: { max_rows: 1000, statement_timeout: 30s }          # optional
```

Everything built for integrations then applies unchanged: **connections** hold the user name and password (or keys), sealed and never shown again, shareable with the organizations below or set per client; **versions** (changing the URL or TLS is a new version, with preview and rollback); **packs and Git sync** carry the document (never the credentials); the **Integrations page** lists it with kind **Database**.

A connection may override the document's URL (`baseUrl`, a URL with the engine's scheme) or fill its `{variables}` (directly, or from organization variables, as for API servers), so one "Client ERP" integration can have a connection per client pointing at that client's server. A database connection also takes two optional settings beside its credentials: `tls_mode` and `tls_ca`, overriding the document's, for clients whose servers use their own CA.

| `engine` | Covers | Default port | URL scheme | Credentials (the connection) | Driver |
|---|---|---|---|---|---|
| `postgres` | PostgreSQL, Amazon RDS and Aurora PostgreSQL, Azure Database for PostgreSQL, CockroachDB, Supabase, Neon | 5432 | `postgres://` | user name and password | `sqlx` (already in the tree) |
| `mysql` | MySQL, MariaDB, Amazon RDS and Aurora MySQL/MariaDB, Azure Database for MySQL, PlanetScale | 3306 | `mysql://` | user name and password | `sqlx` (its `mysql` feature) |
| `mssql` | SQL Server, Azure SQL Database and Managed Instance, Amazon RDS for SQL Server | 1433 | `mssql://` | SQL login and password | `tiberius` (MIT/Apache-2.0, rustls) |
| `mongodb` | MongoDB, MongoDB Atlas, Amazon DocumentDB, Azure Cosmos DB for MongoDB | 27017 | `mongodb://`, `mongodb+srv://` | user name and password | `mongodb` (Apache-2.0) |
| `cosmos` | Azure Cosmos DB for NoSQL | 443 | `https://<account>.documents.azure.com` | account key | REST, signed (HMAC-SHA256) |
| `dynamodb` | Amazon DynamoDB (and DynamoDB Local) | 443 | `https://dynamodb.<region>.amazonaws.com` | AWS access key ID and secret access key | REST, signed (SigV4, `aws-sigv4`) |
| `azure_tables` | Azure Table storage, Cosmos DB for Table | 443 | `https://<account>.table.core.windows.net` | account name and key | REST, signed (SharedKey) |
| `redis` | Redis, Valkey, Amazon ElastiCache and MemoryDB, Azure Cache for Redis | 6379 | `redis://` (`rediss://` for TLS) | user name (`default` for password-only) and password | Huxley's own RESP client (below) |

- **AWS variants are the same engines.** RDS and Aurora speak PostgreSQL or MySQL; DocumentDB speaks MongoDB; ElastiCache and MemoryDB speak Redis. Their CA bundles go in `tls.ca`. IAM database authentication (short-lived tokens instead of a password) is `auth: iam` (sc-331, below).
- **Windows (integrated) authentication** for SQL Server and named instances (SQL Browser) aren't offered: use a SQL login and the instance's port.
- The REST engines (`cosmos`, `dynamodb`, `azure_tables`) go through the engine's egress **HTTP** client, like any HTTP step. The others make TCP connections, under the rules below.

**Add Database** on the Integrations page asks for the engine, a name, the host, port and database (or the URL), TLS, **Read Only** (on by default) and optionally the first connection's credentials; it writes the document, creates the integration (`POST /api/v1/integrations/databases`, `integration:manage`) and the connection (shared with the organizations below by default, `connection:manage`). A database's page shows its engine, URL, TLS and limits where an API's shows actions, and **Test Connection** per connection (`POST /api/v1/integrations/databases/test`), which connects and runs the engine's ping.

`GET /api/v1/integrations/databases?orgId=&family=` lists the databases an organization's workflows can use (the nearest integration with each key, as for actions), with their engine and usable connections, for the editor's pickers.

### 2. Connecting: egress, TLS, timeouts, limits, pools

**Egress.** Every TCP connection goes through the engine's egress policy (`[engine.egress]`), the same as HTTP steps: the host is resolved by Huxley, every address it resolves to is checked (public only unless `allow_private` or `private_hosts` allows it; link-local and metadata addresses never), and the driver connects **to a checked address** while TLS still verifies the host name: `sqlx`'s `hostaddr` (PostgreSQL) and `tls_sni_servername` (MySQL), a socket Huxley opens itself for SQL Server (`tiberius` takes any stream, with `hostname_in_certificate`) and Redis. DNS rebinding therefore can't move a connection after the check. The MongoDB driver resolves and connects itself (seed list, SRV records, and replica-set members a server announces), so Huxley checks the seed hosts before connecting and every server the driver discovers before each operation (it watches the driver's topology events), and refuses the operation, dropping the client, when one isn't allowed. That leaves a short window in which the driver's monitor may open a connection (it sends only `hello`, no credentials or data) to an address the policy refuses; this is documented. Since most databases are on private networks, an MSP will typically add them to `private_hosts` (preferred) or turn on `allow_private`.

**TLS.** `tls.mode` is `verify` (the default: certificate chain and host name checked, against the public roots or `tls.ca` when given), `require` (encrypted, certificate not checked) or `disable` (plain). `rediss://` and `mongodb+srv://` imply TLS. A custom CA is a PEM bundle in the document or the connection's `tls_ca`. Client certificates are a follow-up.

**Timeouts and limits.** Connecting times out after 10 seconds. A statement or operation times out after the document's `limits.statement_timeout` (default 30 s, at most 10 minutes) or the step's `timeout`, whichever is shorter; on PostgreSQL the server enforces it too (`SET LOCAL statement_timeout`), on MySQL `max_execution_time` for reads, and the client drops the connection on time-out everywhere. Results are capped by rows (`max_rows` on the step, default and maximum the document's `limits.max_rows`, default 1000, at most 10000) and by bytes (the egress `max_response_bytes`, 1 MiB by default): what's left out is reported as `truncated: true`, never an error, so a run can't exhaust memory.

**Pools.** Connections are kept for reuse in a pool inside the engine, keyed by the connection's id, the run's organization, the resolved URL and a fingerprint of the credentials and TLS settings. A pooled connection is therefore only reused by the same connection, for the same organization, with the same credentials and target: it can never carry one client's session to another. At most 4 idle connections per key, 64 in all, each dropped after 60 seconds idle or after any error.

**Connections the server closed while idle** (sc-434). A server restart, an idle timeout or a killed session (`pg_terminate_backend`, `KILL`, `CLIENT KILL`) leaves a pooled connection dead without the pool knowing. Before a step uses a pooled direct SQL connection it checks it with the cheapest round trip the server has, which runs nothing of the step's: PostgreSQL's `Sync`, MySQL's `COM_PING`, `SELECT 1` on SQL Server (at most 5 seconds, or the statement timeout when shorter). If that fails, the connection and the others idle under the same key are dropped and the step connects afresh. A Redis connection is looked at as it's taken from the pool, without waiting: if anything can be read on it (the end of the stream, an error, or bytes the server sent unasked) it's dropped. This costs no round trip, as Huxley owns that socket; the SQL drivers don't expose theirs. The `MongoDB` driver keeps and checks its own connections, with retryable reads and writes. Nothing is retried once a step's statement or command has been sent: a connection that breaks then fails the step (`kind: connection`, or the server's error, such as PostgreSQL `57P01`), and is dropped, since the statement may have run. PostgreSQL `57P0x` and `08xxx`, MySQL `1053` and MariaDB `1927`, and SQL Server errors of severity 20 or more mark the connection broken, so it isn't kept.

**Read only.** A database (or a connection, by `read_only` in the document) marked read only refuses write steps (`sql.execute`, `nosql.insert/update/delete`, Redis write commands) before connecting, and runs queries where the server can enforce it: in a `READ ONLY` transaction on PostgreSQL and MySQL. SQL Server has no read-only transaction: there `sql.query` runs inside a transaction that is always rolled back, which stops ordinary writes but isn't a security boundary (a batch can commit). The ADR and the docs say plainly that **a read-only login is the real guarantee**, and the Add Database form says so too.

**Secrets and logs.** Credentials are only in the sealed connection and in memory while connecting. Nothing is logged with a password, a connection string with credentials, query parameters or result rows; tracing records the engine, the connection key, durations and row counts. The step's input (the SQL and its parameter values) and output (the rows) are in the run's journal like any step's, under the usual retention and redaction.

### 3. Steps

All database steps name the database and optionally the connection, both **fixed** (not expressions), as for `integration.action` and `mcp.call`, so publishing can check them and the editor can offer pickers:

```yaml
database: acme-erp     # the integration's key (this organization's or the nearest above)
connection: acme       # optional: a connection key (or a pack's alias); default the nearest usable
```

#### SQL: `sql.query` and `sql.execute`

```yaml
- id: overdue
  type: sql.query
  database: acme-erp
  sql: SELECT id, number, total FROM invoices WHERE due_at < $1 AND status = $2
  params: ["{{ trigger.date }}", open]
  max_rows: 500
- id: close
  type: sql.execute
  database: acme-erp
  sql: UPDATE invoices SET status = 'closed' WHERE id = $1
  params: ["{{ steps.overdue.output.rows[0].id }}"]
```

- **Values are parameters, never text.** `sql` is fixed text: validation refuses expressions in it (`{{`, `{%`), so a value can't be spliced into the statement. Values go in `params`, a list whose items may be expressions, bound with the database's own placeholders: `$1, $2…` on PostgreSQL, `?` on MySQL, `@P1, @P2…` on SQL Server. Each value is bound with the type its JSON has (null, boolean, integer, number, string; objects and lists as JSON); on PostgreSQL the statement is prepared first and each value converted to the parameter's declared type (so a string can fill a `uuid`, `timestamptz`, `numeric` or `date` parameter). Table and column names can't be parameters; a workflow that needs to pick one chooses between fixed statements with `switch`.
- **One statement per step** on PostgreSQL and MySQL (prepared statements allow only one); SQL Server runs the batch it's given.
- `sql.query` returns `{ rows, columns, row_count, truncated }`: `rows` a list of objects by column name (a repeated name gets a suffix, `name_2`), `columns` the names and database types in order. Values come back as JSON: numbers, booleans, strings, `null`; `numeric`/`decimal` as numbers when exact and strings otherwise; dates and times as RFC 3339 strings; `json` as JSON; binary as base64; PostgreSQL arrays as lists. Types it doesn't know come back as `null`, with the column listed in `unsupported` (cast them in the SQL, e.g. `::text`).
- `sql.execute` returns `{ rows_affected }`, for `INSERT`, `UPDATE`, `DELETE` and DDL. It's refused on a read-only database.

#### NoSQL: `nosql.find`, `nosql.get`, `nosql.insert`, `nosql.update`, `nosql.delete`

```yaml
- id: customer
  type: nosql.find
  database: crm-store
  collection: customers          # a Cosmos container, a DynamoDB table, an Azure table
  with:
    filter: { tenant: acme, email: "{{ trigger.email }}", visits: { $gte: 2 } }
    projection: { name: 1, plan: 1 }
    limit: 10
- id: touch
  type: nosql.update
  database: crm-store
  collection: customers
  with:
    key: { id: "{{ steps.customer.output.documents[0].id }}", tenant: acme }
    update: { $set: { last_ticket: "{{ trigger.ticket.id }}" }, $inc: { tickets: 1 } }
```

Each names a fixed `collection` and takes the operation's fields in `with` (values may be expressions). One portable form covers the stores, and each engine translates it into its own **parameters or escaped literals, never by pasting text**:

- **`filter`**: `{field: value}` (equal), or `{field: {$op: value}}` with `$eq $ne $gt $gte $lt $lte $in $exists`, all of which must hold; `a.b` is a nested field. Field names are checked (no quotes, backslashes or control characters) and values are always data: Cosmos DB SQL with `@p0` parameters and quoted property paths (`c["a"]["b"]`); DynamoDB expressions with `#n0` names and `:v0` attribute values (a `Query` when the filter fixes the partition key, with the sort key in the key condition, otherwise a `Scan`); Table Storage `$filter` with typed literals Huxley writes and escapes itself (`'O''Brien'`, `5000000000L`, `datetime'…'`).
- **`key`**: the item's key fields: Cosmos DB's `id` and partition key field (read from the container), DynamoDB's key attributes (read with `DescribeTable`), Table Storage's `{PartitionKey, RowKey}`. `id` is a short form where one value is enough. `nosql.get`, `nosql.update` and `nosql.delete` take a key or a filter (not both); by filter, an update or delete works on the first match, or with `many: true` on up to the database's `maxRows`.
- **`update`**: `$set`, `$unset` and `$inc` (a whole replacement isn't an update). Cosmos DB uses partial document updates (at most ten changes); DynamoDB `UpdateExpression`s; Table Storage merges `$set` properties, and for `$unset` or `$inc` (which it hasn't) reads the entity, changes it in Huxley, and replaces it with `If-Match` on the ETag read, retrying from a fresh read on `412` (sc-340). `upsert: true` creates the item when a key names one that isn't there.
- **`sort`** where the store can: Cosmos DB within one partition (the filter fixes the partition key), or across partitions by running the query with `TOP` and `ORDER BY` in each live partition key range (`x-ms-documentdb-partitionkeyrangeid`, ranges read from `pkranges`, again on `410 Gone`) and merging the answers in Huxley (sc-340), DynamoDB by the sort key of a `Query`; Table Storage returns key order. `projection` lists top-level fields to keep.
- **Inserts** never overwrite: Cosmos DB's create (an `id` is generated when missing), DynamoDB `PutItem` with `attribute_not_exists`, Table Storage's insert.

Outputs are JSON: `{ documents, count, truncated }` for `find` (stopping at the step's `limit`, the database's `maxRows` and the response size limit), `{ document }` (or `null`) for `get`, `{ inserted_id }` or `{ inserted_ids, count }` (the item's key) for `insert`, `{ matched, modified, upserted_id }` for `update` and `{ deleted }` for `delete`. Values are plain JSON both ways: DynamoDB's typed attribute values are converted (numbers as numbers when exact, text otherwise; binary as `{"base64": …}`); Table Storage's `Edm.Int64`, `Edm.DateTime` and `Edm.Binary` become numbers, `{"$date": …}` and `{"base64": …}`, and the same forms are written back with their types. Cosmos DB's `_rid`, `_self` and `_attachments` are left out.

The stores are reached over HTTPS through a client whose resolver checks every address against the egress policy (and IP addresses in URLs are checked before sending); nothing follows redirects. Credentials, in the connection's `login` scheme with an `auth` setting:

| Engine | URL | `auth` | User name / password |
|---|---|---|---|
| `cosmos` | `https://<account>.documents.azure.com/<database>` | `key` (default): `type=master` HMAC signature | anything / the account key |
| | | `entra`: an app's token (`type=aad`) for `https://<host>/.default` | client ID / client secret, `tenant` setting |
| `dynamodb` | `https://dynamodb.<region>.amazonaws.com`, or `?region=` for another endpoint | `key`: SigV4 (`aws-sigv4`), or with a `role_arn` (and `external_id`) setting, the role assumed with the key through STS | access key ID / secret access key, or `secret:session-token` |
| `azure_tables` | `https://<account>.table.core.windows.net` (or an emulator's `http://host:port/<account>`) | `key` (default): `SharedKeyLite` | account (optional) / the account key |
| | | `sas`: appended to each request | anything / the SAS token |
| | | `entra`: a token for `https://storage.azure.com/.default` | client ID / client secret, `tenant` setting |

Entra tokens come from the client-credentials flow at `https://login.microsoftonline.com/<tenant>` (or the connection's `authority`, for national clouds) and are cached until five minutes before they expire, per connection and organization like pooled connections. `http://` URLs (emulators) need TLS set to disable, and `https://` ones TLS on. MongoDB (and DocumentDB, Cosmos DB for MongoDB) is a separate engine behind the same steps, through its driver (sc-305's MongoDB PR).

**Token sign-in for servers (sc-331).** SQL databases and Redis sign in with their password unless the connection's `auth` says otherwise:

| Engine | `auth` | User name / password | Sent as |
|---|---|---|---|
| `postgres`, `mysql` | `iam` (Amazon RDS, Aurora) | access key ID / secret access key (or `secret:session-token`), `db_user`, optional `role_arn`/`external_id`, `region` when the host isn't `*.<region>.rds.amazonaws.com` | the `db_user`'s password: a SigV4-presigned `connect` URL for `rds-db`, good for 15 minutes, made for each new connection |
| `postgres`, `mysql` | `entra` (Azure Database for PostgreSQL / MySQL) | client ID / client secret, `tenant`, `db_user` (the role made for the app) | the password: a token for `https://ossrdbms-aad.database.windows.net/.default` |
| `mssql` | `entra` (Azure SQL) | client ID / client secret, `tenant` | a TDS access token (`database.windows.net`) |
| `redis` | `entra` (Azure Cache for Redis) | client ID / client secret, `tenant`, `db_user` (the app's object ID) | `HELLO 3 AUTH <db_user> <token>` for `https://redis.azure.com/.default`; a pooled connection isn't reused past its token's end, since the cache closes it then |

Tokens need TLS (a token over plain text is refused before connecting), and MySQL sends them with the clear-text plugin, which is only turned on for tokens. Entra tokens are asked for through the engine's egress-checked client, not the database's (whose CA may be its own). Roles are assumed with `huxley_ai::aws::assume`, the same STS code and cache Amazon Bedrock uses (ADR-140), with the STS endpoint from `[engine.ai.aws]`; it lives in `huxley-ai` rather than a crate of its own because the engine already depends on it. The server's own AWS role and Azure managed identities aren't offered to database connections yet: a connection always holds its credentials.

For MongoDB, `nosql.get`, `nosql.update` and `nosql.delete` also take `id` (an `ObjectId` when it looks like one) instead of or with `filter`; `nosql.find` takes `skip`. An update must be update operators (no whole-document replacement), `many` deletes need a non-empty filter, and `$where`, `$function` and `$accumulator` are refused anywhere in a step, since they run JavaScript on the server. URL options are an allowlist (`replicaSet`, `authSource`, `authMechanism` limited to SCRAM, `readPreference`, `retryWrites`, `directConnection`, …): options naming files (`tlsCAFile`, `tlsCertificateKeyFile`) or other mechanisms are refused, and Unix-socket hosts too. The driver reads a custom CA from a file, so Huxley writes the database's PEM to a file named by its SHA-256 under the server's temporary directory.

#### Redis and Valkey: `redis.command`

```yaml
- id: seen
  type: redis.command
  database: cache
  command: SET
  args: ["ticket:{{ trigger.ticket.id }}", "1", EX, 3600, NX]
```

`command` is fixed (any case) and must be on an allowlist of everyday commands, `huxley_hwf::REDIS_COMMANDS`: strings (`GET`, `MGET`, `STRLEN`, `GETRANGE`, `SET`, `MSET`, `SETNX`, `GETDEL`, `GETEX`, `INCR`, `INCRBY`, `INCRBYFLOAT`, `DECR`, `DECRBY`, `APPEND`), keys (`EXISTS`, `TTL`, `PTTL`, `TYPE`, `SCAN` with `COUNT` at most 1000, `DEL`, `UNLINK`, `EXPIRE`, `PEXPIRE`, `EXPIREAT`, `PERSIST`, `RENAME`), hashes (`HGET`, `HMGET`, `HGETALL`, `HKEYS`, `HVALS`, `HLEN`, `HEXISTS`, `HSCAN`, `HSET`, `HSETNX`, `HDEL`, `HINCRBY`, `HINCRBYFLOAT`), lists (`LRANGE`, `LLEN`, `LINDEX`, `LPUSH`, `RPUSH`, `LPOP`, `RPOP`, `LREM`, `LSET`, `LTRIM`), sets (`SMEMBERS`, `SISMEMBER`, `SMISMEMBER`, `SCARD`, `SSCAN`, `SADD`, `SREM`, `SPOP`), sorted sets (`ZRANGE`, `ZSCORE`, `ZMSCORE`, `ZRANK`, `ZCARD`, `ZCOUNT`, `ZSCAN`, `ZADD`, `ZREM`, `ZINCRBY`), streams (`XRANGE`, `XLEN`, `XADD`), `PUBLISH` and `PING`. Administrative, blocking and unbounded commands, and those that change the connection's state (`KEYS`, `FLUSHALL`, `CONFIG`, `EVAL`, `MULTI`, `SELECT`, `CLIENT`, `SUBSCRIBE`, `BLPOP`, `SORT`, …) aren't, so a pooled connection is always as it was opened. `args` are the arguments, sent as one array of bulk strings (strings as they are, numbers and booleans as text, objects and lists as JSON; `null` is refused), so a value can never become a second command. On a read-only database only the read commands run. The output is `{ result }`: the reply as JSON (bulk strings as strings, or `{"base64": …}` when they aren't UTF-8; integers and doubles as numbers, nil as `null`, arrays as lists, maps and `HGETALL` as objects). A reply larger than the egress `max_response_bytes` fails the step with `kind: too_large` (and the connection is dropped).

The client is Huxley's own, small RESP2/RESP3 implementation (`HELLO 3` falling back to RESP2, `AUTH`, `SELECT`): it sends only allowlisted commands, opens its own socket (so the egress rules above apply exactly) and its own TLS (rustls), and limits reply size. The `redis` crate was considered; it needs a newer Rust than Huxley's minimum and brings cluster, pub/sub and script support that the allowlist excludes anyway. Redis Cluster is supported (sc-331): a server whose `HELLO` says `mode: cluster` has its slot map read with `CLUSTER SLOTS` (cached a minute per connection and organization), commands go to the node owning their key's slot, and `MOVED`/`ASK` redirects are followed (at most five); each node is connected to like the first, egress-checked and signed in with the same login, and a node announced by IP has its certificate checked against the URL's host name. sc-340 added: a cluster-wide `SCAN` (masters walked in order of their first slot, with a `<slot>:<cursor>` cursor); Redis Sentinel (`database.redis.sentinel: { master, nodes }`: the Sentinels are asked for the master's address, cached 30 seconds and asked again after a `READONLY` reply or a failed connection, signing in to a Sentinel anonymously first and with the connection's login if it asks); and replica reads (`database.redis.read_from: replica`: read-only commands go to a slot's replica after `READONLY`, or to a replica Sentinel reports healthy).

#### Failures

Each is an error `kind`, so `retry.on` and `try`/`catch` can match:

| Kind | When |
|---|---|
| `database` | The server refused the statement or operation: the database's error code (SQLSTATE, SQL Server error number, MongoDB code, HTTP status for REST engines) and message. |
| `read_only` | A write on a read-only database. |
| `auth` | The server refused the credentials. |
| `connection` | No connection the run's organization can use; or connecting failed (refused, TLS). |
| `egress` | The host isn't allowed by the egress policy. |
| `timeout` | Connecting or the statement took too long. |
| `too_large` | A Redis reply larger than the response size limit (SQL and NoSQL results are truncated instead). |
| `definition` | `database` isn't a database here or above, or is the wrong family for the step (a Redis database in `sql.query`). |

### 4. Permissions, packs, audit, tests

- No new permissions. Adding a database is `integration:manage`; its connections are `connection:manage`; a workflow that uses it is published like any other (`workflow:publish`). A run uses only connections its organization may use, and each use updates the connection's "last used".
- Database steps act on what they're given: under the `trust_ai` rules (ADR-095) they need an approval (or `trust_ai`) when their inputs come from `ai.prompt` or `ai.extract`. That includes `sql.query`, which can write on a connection that isn't read only.
- Publishing checks that each step's `database` is a database at or above the workflow's organization, of the step's family (SQL, NoSQL, Redis). The dependency graph, "used by" and pack reviews list the databases a workflow uses; pack installs bind their connections like any integration's (sc-196).
- Test runs mock database steps like any step (`mocks`).

### 5. Code and size

- `huxley-integrations::database`: the document, the importer, the connection fields, pickers and publish checks.
- `huxley-engine::database`: resolution (the step's database and connection, pinned per run like actions), the egress-checked connect, the pool, and one module per family (`sql`, `redis`, `nosql`), with one per document store (`mongodb`, `cosmos`, `dynamodb`, `tables`, and `azure` for what Cosmos DB and Table Storage share).
- New dependencies: `tiberius` (SQL Server, rustls only, no native TLS or Windows auth), `mongodb` (rustls), and `sqlx`'s `mysql` feature. All permissively licensed (MIT, Apache-2.0) and within `deny.toml`. The MongoDB driver's macros also bring in `tiny-keccak` (CC0-1.0), which has a crate-scoped exception the user approved. Redis is Huxley's own client; the cloud stores use `reqwest`, `aws-sigv4` (already used for Amazon Bedrock) and `hmac` (already in the tree), so they add no crates. The MongoDB driver is the largest; if its build cost is a problem it can go behind a cargo feature that release builds turn on.

### 6. Follow-up: databases on client networks, through an agent

Most client databases aren't reachable from the Huxley server, and opening them to it isn't something MSPs should do. A follow-up can route a connection through a **Huxley Agent at the client's site**, reusing what relays (ADR-138) built:

- A connection gets **Route: Via an agent** and picks an enrolled device (or a site, using its relay-capable devices in order).
- The engine asks the gateway for a **TCP tunnel** to `host:port`; the gateway sends the agent a signed tunnel request (like a task envelope, signed by a dispatch key, naming the run, the connection and the exact target), and the agent's network process opens the TCP connection on its LAN and carries the bytes over a new bidirectional gRPC stream on its existing gateway connection.
- The agent only connects to targets its **local config allows** (`[tunnels] allow = ["10.1.2.3:1433", "sql.acme.local:5432"]`), the same opt-in-by-local-config rule as relays, so Huxley can't turn a device into a way into the client's network on its own.
- TLS stays end to end between the engine and the database (the agent sees only ciphertext when TLS is on), the engine's driver code is unchanged (it gets a stream instead of a socket: exactly the seam the egress connect uses), and the egress policy is replaced by the agent's allowlist for such connections.
- Runners (ADR-007, ADR-025) are the other option for scripts that need a client's network: a runner installed at the client site can already run a script with a database client. They suit custom logic; the agent tunnel suits these steps.

This is not built here.

## Consequences

- Workflows can read and write the common databases MSPs meet, with the credentials, sharing, per-client overrides, packs and Git sync integrations already have, and with values always bound as parameters.
- `Definition` gains one optional field; database integrations have no actions, so code that walks actions sees none.
- The engine holds long-lived TCP connections (pooled, bounded) for the first time; the pool's caps bound the file descriptors and memory they use.
- Read only is enforced by the server where it can be (PostgreSQL, MySQL), by refusal for writes everywhere, and is best effort for SQL Server queries: a read-only login remains the real guarantee.
- Follow-ups: agent tunnels (above, and ADR-151); client certificates; schema browsing (tables and columns) for the editor's autocomplete; a database Poll trigger (new rows since the last run).

## Implementation

Stacked PRs: this ADR, the database integration, the connection framework (egress connect, TLS, pool, limits) and the SQL engines with `sql.query`/`sql.execute`, Add Database, the editor and the docs; then Redis; then the NoSQL engines.
