#!/usr/bin/env python3
"""Write the manifest for the local target/dist bundle."""

import argparse
from datetime import datetime, timezone
import json
import platform
from pathlib import Path
import sys
from hashlib import sha256


SCHEMA = 1


def host_identity():
    system = platform.system()
    os_name = {"Darwin": "macos", "Linux": "linux", "Windows": "windows"}.get(system, system.lower())
    machine = platform.machine().lower()
    arch = {"amd64": "x86_64", "aarch64": "arm64"}.get(machine, machine)
    return os_name, arch


def read_records(path):
    records = []
    if path is None:
        return records
    for line in Path(path).read_text().splitlines():
        if not line.strip():
            continue
        parts = line.split("\t")
        if len(parts) < 3:
            raise ValueError(f"invalid record: {line!r}")
        name, status, seconds = parts[:3]
        record = {
            "name": name,
            "status": status,
            "duration_seconds": round(float(seconds), 3),
        }
        if len(parts) > 3 and parts[3]:
            record["note"] = parts[3]
        records.append(record)
    return records


def file_digest(path):
    digest = sha256()
    size = 0
    with path.open("rb") as stream:
        for chunk in iter(lambda: stream.read(1024 * 1024), b""):
            digest.update(chunk)
            size += len(chunk)
    return size, digest.hexdigest()


def artifact_records(directory):
    artifacts = []
    for path in sorted(entry for entry in directory.rglob("*") if entry.is_file()):
        relative = path.relative_to(directory).as_posix()
        if relative == "manifest.json":
            continue
        size, digest = file_digest(path)
        artifacts.append({"path": relative, "bytes": size, "sha256": digest})
    return artifacts


def iso_time(epoch):
    return datetime.fromtimestamp(epoch, timezone.utc).isoformat(timespec="seconds").replace("+00:00", "Z")


def build_manifest(directory, *, version, commit, dirty, started, finished,
                   steps_file=None, checks_file=None, verification_status="not-run"):
    os_name, arch = host_identity()
    return {
        "schema": SCHEMA,
        "version": version,
        "commit": commit,
        "dirty": bool(dirty),
        "host": {"os": os_name, "arch": arch},
        "started_at": iso_time(started),
        "built_at": iso_time(finished),
        "duration_seconds": round(finished - started, 3),
        "verification": {
            "status": verification_status,
            "checks": read_records(checks_file),
        },
        "steps": read_records(steps_file),
        "artifacts": artifact_records(directory),
    }


def write_manifest(directory, **kwargs):
    directory = Path(directory)
    manifest = build_manifest(directory, **kwargs)
    output = directory / "manifest.json"
    temporary = directory / ".manifest.json.tmp"
    temporary.write_text(json.dumps(manifest, indent=2) + "\n")
    temporary.replace(output)
    return manifest


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("directory", type=Path)
    parser.add_argument("--version", required=True)
    parser.add_argument("--commit", required=True)
    parser.add_argument("--dirty", action="store_true")
    parser.add_argument("--started", required=True, type=float)
    parser.add_argument("--finished", required=True, type=float)
    parser.add_argument("--steps-file", type=Path)
    parser.add_argument("--checks-file", type=Path)
    parser.add_argument("--verification-status", choices=("not-run", "passed", "failed"),
                        default="not-run")
    args = parser.parse_args()
    try:
        manifest = write_manifest(
            args.directory,
            version=args.version,
            commit=args.commit,
            dirty=args.dirty,
            started=args.started,
            finished=args.finished,
            steps_file=args.steps_file,
            checks_file=args.checks_file,
            verification_status=args.verification_status,
        )
    except (OSError, ValueError) as error:
        raise SystemExit(f"Manifest creation failed: {error}") from None
    print(f"Wrote {args.directory / 'manifest.json'} "
          f"({len(manifest['artifacts'])} artifacts, verification={args.verification_status})")


if __name__ == "__main__":
    main()
