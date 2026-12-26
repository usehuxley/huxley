# Malware scanning

Huxley can check every uploaded file for malware before anyone downloads it. That covers files attached to records, attachments taken from inbound email, expense receipts, and storefront item images (clients only see an image once it's scanned clean). Scanning is off until whoever runs your Huxley server turns it on.

**Who this is for:** administrators who review files that were blocked, and the people running the Huxley server, who set up the scanner.

**Before you start:**

- To review files, you need **See uploads the malware scan quarantined or couldn't check** (`platform:file_scans:manage`).
- To set up scanning, you need access to the server's configuration. It can't be turned on from the app.

Huxley works with these scanners:

- **ClamAV:** free and open source, runs next to Huxley as a container.
- **OPSWAT MetaDefender:**
  - **Core:** on your own servers, with many antivirus engines.
  - **Cloud:** hosted by OPSWAT. It needs nothing to run, but every uploaded file is sent to OPSWAT. Make sure that's acceptable for your clients' data before you turn it on.

## How it works

1. A new upload is stored and marked **pending**.
2. The scheduler sends it to the scanner, usually within seconds.
3. The scanner calls it **clean**, or it's **quarantined**: it can never be downloaded, and the finding is recorded.

While a file is pending, it can't be downloaded. People see "Scanning…" until it's done. Set `while_pending = "allow"` to let pending files be downloaded until a scan finds something, for when a slow or unavailable scanner mustn't stop work.

If the scanner can't be reached, or returns an error, Huxley tries again: after 30 seconds, then doubling up to an hour. After 10 failed tries the file is marked **failed**. It's treated like a pending one, so it isn't downloadable unless `while_pending = "allow"`.

When a file is quarantined, Huxley:

- writes a `file.quarantined` audit record, with the file, what it belongs to, and the finding;
- raises a `file.quarantined` event, which a workflow can trigger on, for example to notify your security team or open a ticket.

Files uploaded while scanning was off aren't scanned later, and stay downloadable. Turning scanning off again makes pending files downloadable, since nothing would scan them. Quarantined files stay blocked either way.

## Review blocked files

1. Go to **Settings → Malware Scanning**.
2. Check the **Scanner**: **Answering** means Huxley can reach it, with its version shown; **Not answering** shows the problem. **Files not yet scanned** counts the files waiting.
3. Choose which files to list: **Quarantined** (a scan found something), **Couldn’t Scan** (failed after 10 tries) or **Waiting** (not scanned yet).
4. For each file:
   - **Scan Again** sends it to the scanner once more, for example after the scanner was down.
   - **Delete** removes it. For an attachment, the file goes; for an expense receipt, the receipt goes but the expense entry stays; for a storefront image, the item loses its image.

<Screenshot alt="Settings → Malware Scanning: the Scanner status with an Answering badge and the ClamAV version, Files not yet scanned: 0, the Quarantined, Couldn’t Scan and Waiting filters with counts, and one quarantined file listed with 'Found: Eicar-Test-Signature' and the Scan Again and Delete buttons" />

To be told as soon as something is quarantined, build a workflow that triggers on the `file.quarantined` event, for example to notify your security team or open a ticket.

The same list and actions are in the API, at `/api/v1/platform/file-scans`; see the [API reference](https://docs.usehuxley.io/api/reference/).

## Set up scanning

This section is for the people running the Huxley server.

Scanning is server configuration, set by whoever runs Huxley, not a setting in the app. Scanners usually sit on your internal network, which the app shouldn't be able to point anywhere. A broken setting stops Huxley from starting, rather than holding uploads with nothing to scan them.

### ClamAV

```toml
[uploads.scan]
provider = "clamav"

[uploads.scan.clamav]
address = "tcp://clamav:3310"   # or "unix:/run/clamav/clamd.sock"
timeout_seconds = 120
```

Run `clamav/clamav` alongside Huxley. It downloads signature updates itself.
- **Docker Compose:** set `HUXLEY_SCAN_PROVIDER=clamav` in `.env`, then start the profile: `docker compose --profile clamav up -d`.
- **Kubernetes:** set `scan.provider: clamav` and `scan.clamav.deploy: true` in the chart's values ([Kubernetes](kubernetes.md#malware-scanning)).

ClamAV refuses streams over its `StreamMaxLength` (100 MB by default in recent versions). Keep it above `storage.max_upload_mb`, or larger files will fail to scan.

### MetaDefender

```toml
[uploads.scan]
provider = "metadefender"

[uploads.scan.metadefender]
url = "https://api.metadefender.com/v4"   # Cloud (the default); Core is e.g. "http://metadefender:8008"
# api_key: set HUXLEY_UPLOADS__SCAN__METADEFENDER__API_KEY_FILE to a file holding it
rule = "multiscan"                         # Core only, optional: the workflow rule to scan with
timeout_seconds = 300
```

Huxley sends the file to `POST /file` and asks `GET /file/{data_id}` for the result until it's finished. A file counts as clean only when MetaDefender reports no threat (`scan_all_result_i` 0) and doesn't block it. Any other result quarantines it, including one Huxley doesn't recognize. A rate-limited scan (253) is tried again later.

> MetaDefender **Cloud** has been tested against the real service: a harmless file comes back clean (`0`, `Allowed`), the EICAR test file is quarantined (`1 Infected`, `Blocked`), and a wrong key is reported as refused (401). MetaDefender **Core** has only been tested against a stand-in built from OPSWAT's documented API. It uses the same `POST /file` and `GET /file/{data_id}` calls.
>
> On Cloud, check whether your account enforces private scanning (`enforce_private_scan` at `GET /apikey/`). Free keys don't, so OPSWAT may keep uploaded files and their results where others can find them.

To run the live check yourself: `HUXLEY_TEST_METADEFENDER_KEY_FILE=/path/to/key cargo test -p huxley-scan --test scanners real_metadefender`. Set `HUXLEY_TEST_METADEFENDER_URL` to test a Core server instead. It sends only the EICAR test string and one line of harmless text.

### All settings


| Setting | Default | |
|---|---|---|
| `uploads.scan.provider` | `off` | `off`, `clamav` or `metadefender` |
| `uploads.scan.while_pending` | `hold` | `hold`: not downloadable until clean. `allow`: downloadable until a scan finds something. |
| `uploads.scan.clamav.address` | `tcp://localhost:3310` | |
| `uploads.scan.clamav.timeout_seconds` | `120` | |
| `uploads.scan.metadefender.url` | `https://api.metadefender.com/v4` | |
| `uploads.scan.metadefender.api_key` | none | Use the `_FILE` variable. |
| `uploads.scan.metadefender.rule` | none | |
| `uploads.scan.metadefender.timeout_seconds` | `300` | |
| `uploads.scan.metadefender.poll_milliseconds` | `1000` | |

As with all settings, environment variables work too: for example `HUXLEY_UPLOADS__SCAN__PROVIDER=clamav`.
