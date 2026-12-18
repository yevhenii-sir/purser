"""Generates the SpacetimeDB migration a Purser release needs from the release before it.

    python tools/migration.py generate                       # from the latest release
    python tools/migration.py generate --from v0.16.0        # from that release
    python tools/migration.py generate --db <server>/<db>    # from what a database of yours runs (temporary)
    python tools/migration.py generate --wasm <new.wasm>     # the new module, instead of building it

A release that changes tables in a way SpacetimeDB cannot migrate by itself carries a migration from
the release before it (SpacetimeDB 2.19 custom migrations): a declaration of the old tables, matched
by the old module's schema hash, and a `migrate` function that copies their rows into the new ones.
`spacetime migrate generate` writes both from a running database, so without `--db` this starts a
throwaway local server (`spacetime start --in-memory`), publishes the old release there (downloaded
from GitHub, sha256 checked), asks whether the new module publishes over it in place and, only when
it does not, generates `server/spacetimedb/src/migration/migration_<hash>.rs` and its `migrate.rs`
to fill in (AGENTS.md, Schema rules). Nothing else on your machine changes: the local server and its
identity are thrown away, your `spacetime login` is untouched.

`--db` generates against a database of yours instead (your `spacetime login`): a database `main` was
published to runs a build no release matches, so it gets a temporary migration, removed before the
next release. Exit code 0: generated, or no migration needed; 1: failed.
"""
import argparse
import json
import os
import shutil
import signal
import socket
import subprocess
import sys
import tempfile
import time
import urllib.error
import urllib.request

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
SERVER = os.path.join(ROOT, "server")
MODULE = os.path.join(SERVER, "spacetimedb")
MIGRATIONS = os.path.join(MODULE, "src", "migration")
sys.path.insert(0, SERVER)

import publish_check  # noqa: E402
import releases  # noqa: E402
import stdb  # noqa: E402

BASE_DB = "migration-base"


def build_module():
    """Builds the module's release wasm and returns its path."""
    subprocess.run(["cargo", "build", "-p", "purser", "--target", "wasm32-unknown-unknown", "--release", "--locked"], cwd=SERVER, check=True)
    return os.path.join(SERVER, "target", "wasm32-unknown-unknown", "release", "purser.wasm")


def free_port():
    with socket.socket() as s:
        s.bind(("127.0.0.1", 0))
        return s.getsockname()[1]


def http(method, url, data=None, ctype="application/json", tok=None):
    h = {"Content-Type": ctype}
    if tok:
        h["Authorization"] = f"Bearer {tok}"
    req = urllib.request.Request(url, data=data, method=method, headers=h)
    try:
        with urllib.request.urlopen(req, timeout=300) as r:
            return r.status, r.read().decode("utf-8", "replace")
    except urllib.error.HTTPError as e:
        return e.code, e.read().decode("utf-8", "replace")


def start_server(port, log):
    """`spacetime start --in-memory` on `port`, as a process group of its own (the CLI starts the
    server as a child process, which must go away with it)."""
    kw = {"creationflags": subprocess.CREATE_NEW_PROCESS_GROUP} if os.name == "nt" else {"start_new_session": True}
    proc = subprocess.Popen(["spacetime", "start", "--in-memory", "-l", f"127.0.0.1:{port}"], stdout=log, stderr=subprocess.STDOUT,
                            cwd=tempfile.gettempdir(), **kw)
    base = f"http://127.0.0.1:{port}"
    for _ in range(120):
        if proc.poll() is not None:
            raise RuntimeError("spacetime start exited (see its log above)")
        try:
            urllib.request.urlopen(base + "/v1/ping", timeout=2)
            return proc, base
        except (urllib.error.URLError, OSError):
            time.sleep(0.5)
    stop_server(proc)
    raise RuntimeError(f"no SpacetimeDB answered at {base}")


def stop_server(proc):
    """Stops the CLI and the server it started (its whole process group), even if the CLI already exited."""
    if os.name == "nt":
        subprocess.run(["taskkill", "/T", "/F", "/PID", str(proc.pid)], capture_output=True)
    else:
        _killpg(proc.pid, signal.SIGTERM)
    try:
        proc.wait(timeout=20)
    except subprocess.TimeoutExpired:
        if os.name != "nt":
            _killpg(proc.pid, signal.SIGKILL)
        proc.kill()
        proc.wait(timeout=10)


def _killpg(pgid, sig):
    try:
        os.killpg(pgid, sig)
    except ProcessLookupError:
        pass


def needs_migration(answer):
    """(needed, text): whether a migration has to be generated for the new module over the database
    (it does not publish in place), and the plan. A module that already carries the matching
    migration needs none; an answer that is neither is an error."""
    code, text = publish_check.verdict(answer)
    if code == 0:
        if "with the module's migration" in text:
            text += "\n\nThe module already carries the migration from this schema: nothing to generate."
        return False, text
    if code == 2:
        return True, text
    raise RuntimeError(text)


def generate(server, db, new_wasm, config_path=None):
    """Runs `spacetime migrate generate` and returns the files it wrote under the module."""
    before = set(_files(MIGRATIONS))
    args = ["spacetime"]
    if config_path:
        args += ["--config-path", config_path]
    args += ["migrate", "generate", db, "--server", server, "--bin-path", new_wasm, "--module-path", MODULE, "-y"]
    r = subprocess.run(args, cwd=tempfile.gettempdir(), capture_output=True, text=True)
    sys.stdout.write(r.stdout)
    sys.stderr.write(r.stderr)
    if r.returncode != 0:
        raise RuntimeError("spacetime migrate generate failed")
    return sorted(set(_files(MIGRATIONS)) - before) or sorted(_files(MIGRATIONS))


def _files(top):
    for d, _, names in os.walk(top):
        for n in names:
            yield os.path.relpath(os.path.join(d, n), ROOT)


def report(files):
    print("\nWrote:")
    for f in files:
        print(f"    {f}")
    print("\nNext: fill in migrate.rs (copy the rows of every dropped table into the new ones; a changed")
    print("`purchase` starts `ledger_index::start_reindex` instead of writing the derived tables), make sure")
    print("`mod migration;` is in lib.rs, then check it end to end:")
    print("    python tools/e2e.py --server <local> --wasm <new wasm> --upgrade-from <old wasm>")


def from_release(tag, new_wasm):
    work = tempfile.mkdtemp(prefix="purser-migration-")
    log = open(os.path.join(work, "server.log"), "wb")
    proc = None
    try:
        print(f"Downloading {tag} ...")
        old_wasm = releases.download(tag, os.path.join(work, tag))
        port = free_port()
        print(f"Starting a throwaway SpacetimeDB on 127.0.0.1:{port} ...")
        proc, base = start_server(port, log)
        code, body = http("POST", base + "/v1/identity")
        tok = json.loads(body)["token"]
        with open(old_wasm, "rb") as f:
            code, body = http("PUT", f"{base}/v1/database/{BASE_DB}", f.read(), "application/wasm", tok)
        if code != 200:
            raise RuntimeError(f"publishing {tag} failed: HTTP {code} {body[:300]}")
        with open(new_wasm, "rb") as f:
            needed, text = needs_migration(publish_check.plan(base, BASE_DB, tok, f.read()))
        print(text)
        if not needed:
            print(f"\nNo new migration needed: the module publishes in place over {tag}.")
            return 0
        # The CLI takes the throwaway identity from a config of its own, not your `spacetime login`.
        config = os.path.join(work, "cli.toml")
        with open(config, "w", encoding="utf-8") as f:
            f.write(f'spacetimedb_token = "{tok}"\n')
        report(generate(base, BASE_DB, new_wasm, config))
        return 0
    finally:
        if proc is not None:
            stop_server(proc)
        log.close()
        shutil.rmtree(work, ignore_errors=True)


def from_database(target, new_wasm):
    server, sep, db = target.rpartition("/")
    if not sep or not server or not db:
        raise RuntimeError("--db takes <server>/<database> (a `spacetime server` nickname or a URL, then the name)")
    base = stdb.server_url_raw(server)
    with open(new_wasm, "rb") as f:
        needed, text = needs_migration(publish_check.plan(base, db, stdb.token_raw(), f.read()))
    print(text)
    if not needed:
        print(f"\nNo new migration needed: the module publishes in place over {db}.")
        return 0
    report(generate(server, db, new_wasm))
    print("\nThis migration matches your database only: remove it before the next release.")
    return 0


def main():
    p = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    sub = p.add_subparsers(dest="command", required=True)
    g = sub.add_parser("generate", help="generate the migration of the current module")
    src = g.add_mutually_exclusive_group()
    src.add_argument("--from", dest="tag", help="the release to migrate from (default: the latest)")
    src.add_argument("--db", help="<server>/<database>: migrate from what that database runs (temporary migration)")
    g.add_argument("--wasm", help="the new module (default: build it)")
    a = p.parse_args()
    sys.stdout.reconfigure(errors="replace")
    try:
        new_wasm = os.path.abspath(a.wasm) if a.wasm else build_module()
        if a.db:
            sys.exit(from_database(a.db, new_wasm))
        tags = releases.published()
        tag = a.tag or (tags[-1] if tags else None)
        if not tag:
            raise RuntimeError("no published release to migrate from")
        sys.exit(from_release(tag, new_wasm))
    except (RuntimeError, ValueError, OSError, subprocess.CalledProcessError, stdb.StdbError) as e:
        sys.exit(f"migration.py: {e}")


if __name__ == "__main__":
    main()
