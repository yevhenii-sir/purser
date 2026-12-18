"""Says whether a new module can be published over a database in place, before publishing it.

    python publish_check.py --server maincloud --database <your-billing-db> --wasm purser.wasm

SpacetimeDB plans the migration from the database's current module to the new one (the
`pre_publish` endpoint `spacetime publish` asks first) and this prints it with the release the
database runs (`/healthz` → `build`). Exit code 0: it publishes in place, by itself or with the
module's migration (a release's migration matches the release before it), publish normally. Exit
code 2: it does not. A database on a release that skips releases: upgrade through them in order
with `upgrade.py`. A database `main` was published to (`build` = `dev`): a temporary migration with
`tools/migration.py generate --db`. A release older than the start of the chain: back up with
`backup.py backup`, publish with `--delete-data`, restore. Nothing is published or changed. The
token must be the database owner's: `PURSER_TOKEN`, else the `spacetime login` one.
"""
import argparse
import json
import re
import sys

import releases
from stdb import StdbError, request, server_url, token

_MIGRATION = re.compile(r"Manual migration from schema (0x[0-9a-fA-F]+)")


def plan(base, db, tok, wasm):
    """The server's answer: `{"AutoMigrate": {...}}` or `{"ManualMigrate": {...}}`."""
    out = request("POST", f"{base}/v1/database/{db}/pre_publish?style=NoColor", tok, wasm, "application/octet-stream", timeout=300)
    return json.loads(out)


def on_chain(build):
    """Whether `build` is a release from which upgrades go in place (`releases.CHAIN_START` on)."""
    try:
        return releases.parse(build) >= releases.parse(releases.CHAIN_START)
    except ValueError:
        return False


def verdict(answer, build="", newer=()):
    """(exit code, text) for the server's answer; `build` is the release the database runs
    (`dev`, a tag, or empty when unknown) and picks the advice when it does not publish in place;
    `newer` are the published releases after it (more than one: publish them in order instead)."""
    if "AutoMigrate" in answer:
        a = answer["AutoMigrate"]
        m = _MIGRATION.search(str(a.get("migrate_plan", "")))
        if m:
            lines = [f"Publishes in place with the module's migration from schema {m.group(1)} (no --delete-data)."]
        else:
            lines = ["Publishes in place (no --delete-data)."]
        if a.get("break_clients"):
            lines.append("It disconnects connected clients (a column was added, for example): publish with --break-clients.")
        if a.get("major_version_upgrade"):
            lines.append("It upgrades the database to a new major SpacetimeDB version.")
        if len(newer) > 1:
            lines.append(f"But the database runs {build} and {len(newer)} releases came out since ({', '.join(newer)}): publish them")
            lines.append("in order, so the migration of each runs:  python upgrade.py --database <db>")
        lines.append("")
        lines.append(str(a.get("migrate_plan", "")).rstrip() or "(no schema changes)")
        return 0, "\n".join(lines)
    if "ManualMigrate" in answer:
        m = answer["ManualMigrate"]
        head = ["Does NOT publish in place: " + str(m.get("reason", "")).strip(), ""]
        if on_chain(build):
            return 2, "\n".join(head + [
                f"The database runs {build}, and a release's migration matches the release before it only:",
                "upgrade through every release after it, in order:",
                "    python upgrade.py --database <db> [--to <tag>]",
            ])
        if build == "dev":
            head += [
                "The database runs a build that is not a release (build: dev). For a test database `main` is",
                "published to, generate a temporary migration (removed before the next release):",
                "    python tools/migration.py generate --db <server>/<db>",
                "",
                "Or back up, publish with --delete-data, restore:",
            ]
        else:
            head.append("Back up, publish with --delete-data, restore:")
        return 2, "\n".join(head + [
            "    python backup.py backup  --database <db> --dir backups/<date>",
            "    spacetime publish --delete-data -b purser.wasm <db>",
            "    python backup.py restore --database <db> --dir backups/<date>",
        ])
    return 1, f"Unexpected answer: {json.dumps(answer)[:500]}"


def main():
    p = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    p.add_argument("--server", default="maincloud", help="a `spacetime server` nickname or a URL")
    p.add_argument("--database", required=True)
    p.add_argument("--wasm", required=True, help="the module to publish (purser.wasm of the release)")
    a = p.parse_args()
    base = server_url(a.server)
    with open(a.wasm, "rb") as f:
        wasm = f.read()
    try:
        answer = plan(base, a.database, token(), wasm)
    except StdbError as e:
        sys.exit(f"pre_publish failed: {e}")
    try:
        build = releases.database_build(base, a.database)["build"]
    except (OSError, ValueError, LookupError):
        build = ""
    newer = []
    if on_chain(build):
        try:
            tags = releases.published()
            newer = [t for t in tags if releases.parse(t) > releases.parse(build)]
        except (OSError, ValueError):
            pass
    code, text = verdict(answer, build, newer)
    # The plan draws with box characters a legacy console code page may not have.
    sys.stdout.reconfigure(errors="replace")
    print(f"Database build: {build or 'unknown'}")
    print(text)
    sys.exit(code)


if __name__ == "__main__":
    main()
