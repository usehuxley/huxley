#!/usr/bin/env python3
"""Refreshes huxley-discovery's MAC vendor table from the IEEE registry.

Reads the IEEE Registration Authority's public MA-L, MA-M and MA-S listings
(https://standards-oui.ieee.org/) and writes
crates/huxley-discovery/data/oui.tsv.gz: one `<hex prefix>\t<organization>`
line per assignment (6, 7 or 9 hex digits), sorted, gzipped without a
timestamp so the same listings give the same bytes.

Wireshark's `manuf` file is GPL-2.0: don't use it (ADR-158).

Usage: scripts/update-oui.py [oui.csv mam.csv oui36.csv]
With no arguments it downloads the three listings first. Run it with
`just oui-update`; nothing fetches them at build time.
"""

import csv
import gzip
import io
import pathlib
import sys
import tempfile
import urllib.request

SOURCES = [
    "https://standards-oui.ieee.org/oui/oui.csv",
    "https://standards-oui.ieee.org/oui28/mam.csv",
    "https://standards-oui.ieee.org/oui36/oui36.csv",
]
LENGTHS = {"MA-L": 6, "MA-M": 7, "MA-S": 9}
OUT = pathlib.Path(__file__).resolve().parent.parent / "crates/huxley-discovery/data/oui.tsv.gz"


def download(directory: pathlib.Path) -> list[pathlib.Path]:
    paths = []
    for url in SOURCES:
        path = directory / url.rsplit("/", 1)[1]
        request = urllib.request.Request(url, headers={"User-Agent": "huxley-oui-refresh"})
        with urllib.request.urlopen(request, timeout=60) as response:  # noqa: S310 (fixed https URLs)
            path.write_bytes(response.read())
        paths.append(path)
    return paths


def clean(name: str) -> str:
    # One line of plain text: no tabs, line breaks or runs of spaces.
    return " ".join(name.replace("\t", " ").split())[:120]


def read(paths: list[pathlib.Path]) -> dict[str, str]:
    table: dict[str, str] = {}
    for path in paths:
        with path.open(newline="", encoding="utf-8") as f:
            for row in csv.DictReader(f):
                registry = row.get("Registry", "")
                prefix = row.get("Assignment", "").strip().upper()
                name = clean(row.get("Organization Name", ""))
                length = LENGTHS.get(registry)
                if length is None or len(prefix) != length or not name:
                    continue
                if any(c not in "0123456789ABCDEF" for c in prefix):
                    continue
                # "IEEE Registration Authority" holds the blocks that MA-M
                # and MA-S split up: the smaller assignment names the vendor.
                table[prefix] = name
    return table


def main() -> None:
    if len(sys.argv) > 1:
        table = read([pathlib.Path(p) for p in sys.argv[1:]])
    else:
        with tempfile.TemporaryDirectory() as d:
            table = read(download(pathlib.Path(d)))
    if len(table) < 30000:
        sys.exit(f"only {len(table)} assignments: the listings look wrong")
    text = "".join(f"{k}\t{v}\n" for k, v in sorted(table.items()))
    buf = io.BytesIO()
    with gzip.GzipFile(fileobj=buf, mode="wb", mtime=0, compresslevel=9) as g:
        g.write(text.encode("utf-8"))
    OUT.write_bytes(buf.getvalue())
    print(f"{OUT}: {len(table)} assignments, {len(buf.getvalue())} bytes")


if __name__ == "__main__":
    main()
