#!/usr/bin/env python3
"""Checks that agent-platforms.yml's pull_request paths cover every
workspace crate the agent jobs compile (sc-396): the agent crates and
everything they depend on in the workspace, dev-dependencies included
(`cargo test` builds those too). Prints the missing ones and fails."""

import fnmatch
import json
import os
import re
import subprocess
import sys

ROOTS = ["huxley-agent", "huxley-agent-tpm-win", "huxley-agent-netwin", "huxley-agent-gss", "huxley-agent-macos"]
WORKFLOW = os.path.join(os.path.dirname(__file__), "..", "workflows", "agent-platforms.yml")


def patterns():
    lines = open(WORKFLOW, encoding="utf-8").read().splitlines()
    out, inside = [], False
    for line in lines:
        if re.match(r"^  pull_request:", line):
            inside = True
            continue
        if inside and re.match(r"^\S", line):
            break
        m = re.match(r'^\s+- "([^"]+)"$', line)
        if inside and m:
            out.append(m.group(1))
    return out


def main():
    meta = json.loads(
        subprocess.check_output(["cargo", "metadata", "--format-version", "1", "--locked"])
    )
    root = meta["workspace_root"]
    members = set(meta["workspace_members"])
    packages = {p["id"]: p for p in meta["packages"] if p["id"] in members}
    by_name = {p["name"]: p["id"] for p in packages.values()}
    nodes = {n["id"]: n for n in meta["resolve"]["nodes"]}
    seen, todo = set(), [by_name[n] for n in ROOTS]
    while todo:
        pid = todo.pop()
        if pid in seen:
            continue
        seen.add(pid)
        todo.extend(d["pkg"] for d in nodes[pid]["deps"] if d["pkg"] in members)
    globs = patterns()
    missing = []
    for pid in sorted(seen, key=lambda i: packages[i]["name"]):
        rel = os.path.relpath(os.path.dirname(packages[pid]["manifest_path"]), root)
        probe = f"{rel}/src/lib.rs"
        if not any(fnmatch.fnmatchcase(probe, g) for g in globs):
            missing.append(rel)
    if missing:
        print("agent-platforms.yml's pull_request paths miss crates the agent jobs build:")
        for rel in missing:
            print(f'      - "{rel}/**"')
        sys.exit(1)
    print(f"{len(seen)} workspace crates, all covered.")


main()
