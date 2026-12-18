"""Upgrades a Purser database through every release after the one it runs, in order, in place.

    python upgrade.py --server maincloud --database <your-billing-db> [--to v0.20.0] [--dry-run] [--no-backup]

A release's migration matches the module of the release before it only (SpacetimeDB 2.19 custom
migrations), so a database three releases behind publishes each of the three in turn. This reads the
release the database runs (`/healthz` → `build`), lists the published releases of Purser on GitHub,
backs the database up with `backup.py` (`backups/<UTC date>-<build>`, `--backup-dir` to change), then
for each release: downloads `purser.wasm` and checks its sha256, asks the server's `pre_publish`
plan, publishes in place and checks the database now runs that release. The first step that cannot
go on stops the chain with the release the database is on (it is whole and running); run the
command again to continue from there.

Exit code 0: the database runs the target release (or already did). 1: stopped at a step (the reason
is printed). 2: refused: the database runs a build that is not a release (`dev`: a database that
`main` was published to; give it a temporary migration with `tools/migration.py --db`), a release
older than the start of the chain (back up, publish with `--delete-data`, restore:
docs/self-hosting.md), or an unknown target. `--dry-run` prints the steps and the first one's plan
and changes nothing. The token must be the database owner's: `PURSER_TOKEN`, else the
`spacetime login` one.
"""
import argparse
import datetime
import http.client
import os
import subprocess
import sys
import tempfile
import urllib.parse

import publish_check
import releases
import stdb

HERE = os.path.dirname(os.path.abspath(__file__))


def take_backup(base, db, directory):
    """`backup.py backup` of the database into `directory`; True when it worked."""
    directory = os.path.abspath(directory)  # backup.py runs from this folder
    r = subprocess.run([sys.executable, "backup.py", "backup", "--server", base, "--database", db, "--dir", directory], cwd=HERE)
    return r.returncode == 0


def publish(base, db, tok, wasm, auto):
    """Publishes `wasm` over the database in place (never `clear`); `auto` is the `AutoMigrate` plan,
    whose token approves a change that disconnects clients."""
    query = ""
    if auto.get("break_clients"):
        query = "?" + urllib.parse.urlencode({"policy": "BreakClients", "token": str(auto.get("token", ""))})
    name = urllib.parse.quote(db, safe="-_")
    return stdb.request("PUT", f"{base}/v1/database/{name}{query}", tok, wasm, "application/wasm", timeout=300)


def _is_release(build):
    try:
        releases.parse(build)
        return True
    except ValueError:
        return False


def run(base, db, tok, target=None, backup=True, dry_run=False, out=print, backup_dir=None, repo=releases.REPO):
    """Upgrades `db` to `target` (default: the latest release of `repo`). Returns the exit code (see the docstring)."""
    try:
        current = releases.database_build(base, db)["build"]
    except LookupError as e:
        out(f"Refused: {e}.")
        return 2
    if not _is_release(current):
        out(f"{db} runs a build that is not a release (build: {current}): no release's migration matches it.")
        out("For a test database `main` is published to, generate a temporary migration:")
        out(f"    python tools/migration.py generate --db <server>/{db}")
        return 2
    if releases.parse(current) < releases.parse(releases.CHAIN_START):
        out(f"{db} runs {current}, older than v{releases.CHAIN_START.lstrip('v')}, where in-place upgrades start.")
        out("Back up, publish the new release with --delete-data, restore (docs/self-hosting.md):")
        out(f"    python backup.py backup  --database {db} --dir backups/<date>")
        out(f"    spacetime publish --delete-data -b purser.wasm {db}")
        out(f"    python backup.py restore --database {db} --dir backups/<date>")
        return 2
    tags = releases.published(repo)
    if not tags:
        out(f"No published releases found in {repo}.")
        return 2
    wanted = target or tags[-1]
    target = next((t for t in tags if _is_release(wanted) and releases.parse(t) == releases.parse(wanted)), None)
    if target is None:
        out(f"{wanted} is not a published release of {repo} (latest: {tags[-1]}).")
        return 2
    steps = releases.path(current, target, tags)
    if not steps:
        out(f"{db} runs {current}: nothing to do for {target}.")
        return 0
    out(f"{db} runs {current}. Steps to {target}: {' -> '.join(steps)}")

    with tempfile.TemporaryDirectory(prefix="purser-upgrade-") as work:
        if dry_run:
            # Only the first step can be planned: the next ones depend on the database after it.
            answer = publish_check.plan(base, db, tok, _read(releases.download(steps[0], os.path.join(work, steps[0]), repo)))
            out(f"Plan of {steps[0]}:")
            out(publish_check.verdict(answer)[1])
            out("Dry run: nothing published. Every later step is checked the same way before it is published.")
            return 0
        if backup:
            directory = backup_dir or os.path.join("backups", f"{datetime.datetime.now(datetime.timezone.utc):%Y-%m-%d}-{current}")
            out(f"Backing up to {directory} ...")
            if not take_backup(base, db, directory):
                out(f"The backup failed: nothing published, {db} runs {current}.")
                return 1
        for tag in steps:
            def stop(reason):
                out(f"Stopped before {tag}: {reason}")
                out(f"{db} is on {current} (whole and running). Run the command again to continue from there.")
                return 1
            try:
                wasm = _read(releases.download(tag, os.path.join(work, tag), repo))
            except (ValueError, OSError, http.client.HTTPException) as e:
                return stop(f"download failed: {e}")
            try:
                answer = publish_check.plan(base, db, tok, wasm)
            except stdb.StdbError as e:
                return stop(f"pre_publish failed: {e}")
            if "AutoMigrate" not in answer:
                reason = str(answer.get("ManualMigrate", {}).get("reason", "")).strip() or str(answer)[:300]
                return stop(f"it does not publish in place: {reason}")
            out(f"Publishing {tag} ...")
            try:
                publish(base, db, tok, wasm, answer["AutoMigrate"])
            except stdb.StdbError as e:
                # A timeout on our side may still have reached the server, which goes on with the
                # update: say what the database runs now, not what it ran before.
                out(f"Publishing {tag} failed: {e}")
                try:
                    now = releases.database_build(base, db)["build"]
                except (OSError, ValueError) as err:
                    out(f"Which release {db} runs is unknown ({err}): wait, check /healthz, then run the command again.")
                    return 1
                out(f"{db} is on {now}. If the publish timed out, wait a minute and check /healthz before running the command again.")
                return 1
            try:
                now = releases.database_build(base, db)["build"]
            except (OSError, ValueError) as e:
                out(f"Published {tag}, but its /healthz did not answer ({e}): check which build {db} runs, then run the command again.")
                return 1
            if now != tag:
                current = now
                return stop(f"after the publish the database reports build {now}, not {tag}")
            current = tag
            out(f"{db} runs {tag}.")
    out(f"Done: {db} runs {current}.")
    return 0


def _read(path):
    with open(path, "rb") as f:
        return f.read()


def main():
    p = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    p.add_argument("--server", default="maincloud", help="a `spacetime server` nickname or a URL")
    p.add_argument("--database", required=True)
    p.add_argument("--to", help="the release to upgrade to (default: the latest)")
    p.add_argument("--dry-run", action="store_true", help="print the steps and the first one's plan, publish nothing")
    p.add_argument("--no-backup", action="store_true", help="skip the backup before the first step")
    p.add_argument("--backup-dir", help="where the backup goes (default: backups/<UTC date>-<build>)")
    p.add_argument("--repo", default=releases.REPO, help=f"the GitHub repository of the releases (default: {releases.REPO})")
    a = p.parse_args()
    base = stdb.server_url(a.server)
    # The plans draw with box characters a legacy console code page may not have.
    sys.stdout.reconfigure(errors="replace")
    try:
        code = run(base, a.database, stdb.token(), a.to, backup=not a.no_backup, dry_run=a.dry_run, backup_dir=a.backup_dir, repo=a.repo)
    except (stdb.StdbError, OSError, ValueError, http.client.HTTPException) as e:
        sys.exit(f"upgrade failed: {e}")
    sys.exit(code)


if __name__ == "__main__":
    main()
