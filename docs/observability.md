# Observability

This page explains how to watch a running Huxley: sending its traces, metrics and logs to your monitoring, importing the ready-made Grafana dashboards, and loading the alert rules.

**Who this is for:** people running the Huxley server.

Huxley sends traces, metrics and logs over OpenTelemetry (OTLP) when an endpoint is set. [`deploy/observability`](https://github.com/usehuxley/huxley/tree/main/deploy/observability) holds what you need to watch it:

- `otel-collector.yaml`: an OpenTelemetry Collector configuration. It tail-samples traces, keeping every error and every slow request, and serves metrics for Prometheus to scrape on port `8889`.
- `dashboards/`: two Grafana dashboards, **Huxley — Service** and **Huxley — Workflow engine**.
- `alerts/huxley.rules.yaml`: Prometheus alert rules, with unit tests.

For a quick check without any of this, see [Check the platform status](operations.md#check-the-platform-status).

## Turn telemetry on

- **Docker Compose:**
  1. Set `HUXLEY_OTLP_ENDPOINT=http://otel-collector:4317` in `.env`.
  2. Start the collector with the stack: `docker compose --profile observability up -d`.
  3. Point Prometheus at the collector's port `8889`, or change `otel-collector.yaml` to send to your own backend.
- **Helm:** set `telemetry.otlpEndpoint` to your collector, and `telemetry.environment` if it isn't `production`.
- **Cloud templates:** set the `otlp_endpoint` variable (AWS and Azure).
- **Anywhere else:** set `HUXLEY_TELEMETRY__OTLP_ENDPOINT`. The other telemetry settings, including sampling, are in [Configuration](configuration.md#telemetry).

### Logs

Every process also writes logs to standard output, as JSON by default (`HUXLEY_TELEMETRY__LOG_FORMAT=pretty` for reading by eye). `HUXLEY_TELEMETRY__LOG_FILTER` (or `RUST_LOG`) sets the level, for example `info,huxley=debug`.

## Metrics

Names follow the OpenTelemetry semantic conventions where there is one. Prometheus shows dots as underscores, with units and `_total` added; the names below are the Prometheus ones. Every process is its own `instance` (its pod or host name), and `job` is the service name (`huxley`).

| Metric | Labels | What it is |
|---|---|---|
| `http_server_request_duration_seconds` (histogram) | `http_route`, `http_request_method`, `http_response_status_code` | API, portal API and SCIM requests. The route is the template (`/api/v1/tickets/{id}`), never the raw path. |
| `huxley_rate_limit_rejected_total` | `scope` (`login`, `public_forms`, `oauth`, `integration_events`) | Requests refused by a [rate limit](operations.md#rate-limits) |
| `db_client_connection_count` | `db_client_connection_pool_name` (`main`, `listen`), `db_client_connection_state` (`used`, `idle`) | Each process's database connections |
| `db_client_connection_max` | `db_client_connection_pool_name` | The most each pool may open (`database.max_connections`) |
| `huxley_job_duration_seconds` (histogram) | `kind` (`step`, `advance`, `deadline`), `outcome` (`ok`, `error`) | Workflow jobs, as workers ran them |
| `huxley_jobs_dead_lettered_total` | `kind` | Jobs set aside after repeated failures |
| `huxley_runs_finished_total` | `status` (`succeeded`, `failed`, `cancelled`) | Finished workflow runs |
| `huxley_jobs` | `kind`, `state` (`due`, `running`, `scheduled`, `dead`) | The job queue, read every 15 seconds by the scheduler |
| `huxley_jobs_oldest_due_seconds` | | How long the oldest job due to run has waited for a worker. This is the clearest sign workers are short. |
| `huxley_audit_unsealed` | | Audit records committed but not yet sealed into the hash chain |
| `huxley_audit_stream_behind`, `huxley_audit_stream_failures` | `stream` | Each SIEM stream's backlog, and its failed attempts in a row |
| `huxley_backup_last_success_seconds`, `huxley_backup_failures` | | While [built-in backups](backup.md#built-in-backups) are on: when the last one succeeded (Unix time), and how many failed since |

The scheduler reports the queue, audit and backup gauges. With two schedulers, the dashboards take the larger value.

## Import the dashboards

1. In Grafana, go to **Dashboards → New → Import**.
2. Upload `deploy/observability/dashboards/huxley-service.json`, choose your Prometheus data source, and import it.
3. Do the same with `huxley-engine.json`.

You can also provision them. Each dashboard can filter by service.

- **Service:** requests, errors and latency, the slowest and busiest routes, errors by route, database pool use by process, and rate limit refusals.
- **Workflow engine:**
  - the oldest waiting job, and jobs by kind and state;
  - throughput and p95 duration by kind;
  - runs by status;
  - how busy each worker process is;
  - unsealed audit records, and SIEM stream backlogs.

The JSON is generated: to change a dashboard, edit `generate.py` and run it (Python 3.12+). CI checks the two match.

## Load the alert rules

Load `deploy/observability/alerts/huxley.rules.yaml` into Prometheus (`rule_files`), into Mimir or Grafana alerting, or wrap its groups in a `PrometheusRule` for the Prometheus Operator. To run its tests, as CI does:

```sh
promtool test rules deploy/observability/alerts/huxley.rules.test.yaml
```

| Alert | Fires when | What to do |
|---|---|---|
| `HuxleyApiErrors` (critical) | More than 5% of requests answer 5xx for 10 minutes | Check the API logs and the database. |
| `HuxleyApiSlow` | p95 latency is over 2 seconds for 15 minutes | Check the slowest routes on the Service dashboard, and database load. |
| `HuxleyJobsWaiting` (critical) / `HuxleyJobsDelayed` | A due job has waited more than 5 minutes (or more than 1 minute, for 10 minutes) | Workers are down, stuck or too few: check them, or add workers. |
| `HuxleyJobsDeadLettered` | Any job is set aside after repeated failures | See [Retry jobs set aside](operations.md#retry-jobs-set-aside). |
| `HuxleyRunsFailing` | More than a quarter of runs fail for 15 minutes | Look at failing runs under **Engine → Runs**. |
| `HuxleySchedulerSilent` (critical) | No queue metrics for 10 minutes | Timers, schedules, retention, sealing and streaming have stopped, or telemetry has. Check the scheduler. |
| `HuxleyAuditNotSealing` (critical) | More than 100 records stay unsealed for 10 minutes | Check the scheduler. |
| `HuxleyAuditStreamFailing` / `HuxleyAuditStreamBehind` | A SIEM stream fails 5 times in a row, or falls 10,000 records behind for 30 minutes | Check the stream's error under **Settings → Audit Streaming**. |
| `HuxleyBackupFailing` / `HuxleyBackupStale` | A built-in backup failed (for 5 minutes), or none has succeeded for two days | See **Settings → Backups** for the error, and check a scheduler is running. |
| `HuxleyDatabasePoolSaturated` | A process uses over 90% of a pool's maximum for 10 minutes | Raise `database.max_connections`, add processes, or add [PgBouncer](kubernetes.md#pgbouncer). |
| `HuxleySignInsRateLimited` | More than 30 sign-ins a minute are refused for 10 minutes | Possibly password spraying: check the audit log for the addresses. |
