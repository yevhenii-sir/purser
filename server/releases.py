"""Purser's releases on GitHub: their order, the path between two of them, downloads, and which
release a database runs.

A release's migration (SpacetimeDB 2.19 custom migrations) matches the module of the release before
it only, so a database upgrades through every release in between, in order: `upgrade.py` walks that
path, `publish_check.py` and `tools/migration.py` read the rest from here. Standard library only.
"""
import hashlib
import json
import os
import re
import urllib.error
import urllib.parse
import urllib.request

REPO = "yevhenii-sir/purser"
# The oldest release a chain of in-place upgrades may start from. Databases on older releases move
# with `backup.py` and a publish with `--delete-data` (docs/self-hosting.md).
CHAIN_START = "0.15.0"
USER_AGENT = "purser-upgrade"

_VERSION = re.compile(r"^v?(\d+)\.(\d+)\.(\d+)$")


def parse(tag):
    """(major, minor, patch) of `v0.16.0` / `0.16.0`; ValueError for anything else (`dev`, `v1.0.0-rc1`)."""
    m = _VERSION.match(tag.strip())
    if not m:
        raise ValueError(f"not a release version: {tag!r}")
    return tuple(int(x) for x in m.groups())


class SameHostAuthRedirect(urllib.request.HTTPRedirectHandler):
    """Follows redirects, but drops the GitHub token when one leaves the host it was meant for."""

    def redirect_request(self, req, fp, code, msg, headers, newurl):
        new = super().redirect_request(req, fp, code, msg, headers, newurl)
        if new is not None and urllib.parse.urlsplit(new.full_url).hostname != urllib.parse.urlsplit(req.full_url).hostname:
            new.remove_header("Authorization")
        return new


OPENER = urllib.request.build_opener(SameHostAuthRedirect)


def _open(url, timeout):
    headers = {"User-Agent": USER_AGENT, "Accept": "application/json, */*"}
    gh = os.environ.get("GH_TOKEN") or os.environ.get("GITHUB_TOKEN")
    if gh and url.startswith("https://api.github.com/"):
        headers["Authorization"] = f"Bearer {gh}"
    return OPENER.open(urllib.request.Request(url, headers=headers), timeout=timeout)


def fetch(url, timeout=60):
    """The body of a GET (raises urllib errors). `GH_TOKEN` / `GITHUB_TOKEN`, when set, goes to the
    GitHub API only (its limit without a token is 60 calls an hour per address, which CI runners share),
    and not on through a redirect to another host."""
    with _open(url, timeout) as res:
        return res.read()


def fetch_page(url, timeout=60):
    """(body, Link header) of a GET of a paged GitHub API list."""
    with _open(url, timeout) as res:
        return res.read(), res.headers.get("Link", "") if getattr(res, "headers", None) else ""


def _next_page(link):
    for part in link.split(","):
        m = re.match(r'\s*<([^>]+)>\s*;\s*rel="next"', part)
        if m:
            return m.group(1)
    return None


def published(repo=REPO):
    """Tags of the published releases (no drafts, no pre-releases), oldest first, every page of them."""
    tags = []
    url = f"https://api.github.com/repos/{repo}/releases?per_page=100"
    while url:
        body, link = fetch_page(url)
        for r in json.loads(body):
            if r.get("draft") or r.get("prerelease"):
                continue
            try:
                parse(r["tag_name"])
            except ValueError:
                continue
            tags.append(r["tag_name"])
        url = _next_page(link)
    return sorted(tags, key=parse)


def path(current, target, tags):
    """The releases to publish, in order, to go from `current` to `target`: every tag newer than
    `current` and not newer than `target`. Empty when `current` is at or past `target`."""
    lo, hi = parse(current), parse(target)
    return [t for t in sorted(tags, key=parse) if lo < parse(t) <= hi]


def download(tag, dest_dir, repo=REPO):
    """Downloads the release's `purser.wasm` into `dest_dir` and checks it against its
    `purser.wasm.sha256`. Returns the file's path; raises ValueError when the digest differs."""
    base = f"https://github.com/{repo}/releases/download/{tag}"
    wasm = fetch(f"{base}/purser.wasm", timeout=300)
    expected = fetch(f"{base}/purser.wasm.sha256").decode("utf-8", "replace").split()
    actual = hashlib.sha256(wasm).hexdigest()
    if not expected or expected[0].lower() != actual:
        raise ValueError(f"sha256 of purser.wasm of {tag} does not match its purser.wasm.sha256 (broken download?)")
    os.makedirs(dest_dir, exist_ok=True)
    out = os.path.join(dest_dir, "purser.wasm")
    with open(out, "wb") as f:
        f.write(wasm)
    return out


def database_build(base, db):
    """`{"version": ..., "build": ...}` of the module a database runs, from its `/healthz` (LookupError
    when there is no such database or no report): `build` is
    the release tag the module was built for, `dev` for any other build. Releases before `build`
    existed (0.15.0 and older) report none: they are named `v<version>` (a `main` build of those days
    looks the same, and the `pre_publish` check before every step stops one that cannot move on)."""
    url = f"{base}/v1/database/{db}/route/healthz"
    try:
        body = fetch(url)
    except urllib.error.HTTPError as e:
        if e.code == 404:
            raise LookupError(f"no database {db} at {base} (or it is not a Purser database)")
        # A stopped worker answers 503 with the same report.
        body = e.read()
    try:
        report = json.loads(body)
    except ValueError:
        raise LookupError(f"{db} at {base} answers /healthz without a report: is it a Purser database?")
    version = str(report.get("version", ""))
    build = report.get("build")
    if build is None:
        build = f"v{version}" if version else "dev"
    return {"version": version, "build": str(build) or "dev"}
