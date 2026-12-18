#!/usr/bin/env sh
# Publishes (or upgrades) the billing module on the SpacetimeDB server of docker-compose.yml.
#
#   ./publish.sh                         # download the latest release and publish it to $BILLING_DB
#   ./publish.sh --release v0.1.0        # a specific release
#   ./publish.sh --wasm ../../server/target/wasm32-unknown-unknown/release/purser.wasm
#   ./publish.sh --token                 # print the owner token (admin page sign-in)
#
# The SpacetimeDB CLI runs inside the `cli` container; only Docker and curl are needed on the host.
# The first publish creates the owner identity, kept in the `stdb-cli` volume. Upgrading is the
# same command: it never deletes data (no --delete-data). A database several releases behind is
# published every release after its own in turn (a release's migration matches the release before it).
set -eu

REPO="yevhenii-sir/purser"
SERVER_URL="http://spacetimedb:3000"
# The oldest release in-place upgrades start from (server/releases.py, CHAIN_START).
CHAIN_START="0.15.0"

# Git Bash on Windows: keep container paths like /module/... as they are.
export MSYS_NO_PATHCONV=1

usage() {
    sed -n '2,12p' "$0" | sed 's/^# \{0,1\}//'
    exit "${1:-0}"
}

# KEY=VALUE from .env without evaluating it as shell code.
env_value() {
    [ -f .env ] || return 0
    sed -n "s/^[[:space:]]*$1[[:space:]]*=[[:space:]]*//p" .env | tail -n 1 | sed 's/[[:space:]]*$//; s/^"\(.*\)"$/\1/'
}

DB=""
RELEASE=""
WASM=""
SHOW_TOKEN=0

while [ $# -gt 0 ]; do
    case "$1" in
        --wasm) WASM="${2:?--wasm needs a path}"; shift 2 ;;
        --release) RELEASE="${2:?--release needs a tag}"; shift 2 ;;
        --token) SHOW_TOKEN=1; shift ;;
        -h|--help) usage 0 ;;
        -*) echo "Unknown option: $1" >&2; usage 1 ;;
        *) DB="$1"; shift ;;
    esac
done

# --wasm is relative to the caller's directory; everything else to this folder.
if [ -n "$WASM" ]; then
    [ -f "$WASM" ] || { echo "No such file: $WASM" >&2; exit 1; }
    WASM="$(cd "$(dirname "$WASM")" && pwd)/$(basename "$WASM")"
fi
cd "$(dirname "$0")"

DB="${DB:-${BILLING_DB:-$(env_value BILLING_DB)}}"
RELEASE="${RELEASE:-${BILLING_RELEASE:-$(env_value BILLING_RELEASE)}}"
RELEASE="${RELEASE:-latest}"

# `docker compose run` needs -T when there is no terminal (CI, pipes).
TTY_FLAG=""
[ -t 0 ] || TTY_FLAG="-T"

if [ "$SHOW_TOKEN" = 1 ]; then
    exec docker compose run --rm -T cli login show --token
fi

case "$DB" in
    ""|*"<"*|*">"*)
        echo "Set BILLING_DB in .env (copy .env.example) or pass the database name: ./publish.sh my-billing" >&2
        exit 1 ;;
esac
if ! printf '%s' "$DB" | grep -Eq '^[a-z0-9]+(-[a-z0-9]+)*$'; then
    echo "Invalid database name '$DB': lowercase letters and digits separated by dashes." >&2
    exit 1
fi

# The port docker compose publishes: the environment first, then .env, as compose reads it.
PORT="${SPACETIMEDB_PORT:-$(env_value SPACETIMEDB_PORT)}"
PORT="${PORT:-3000}"
DB_URL="http://127.0.0.1:$PORT/v1/database/$DB"
HEALTHZ="$DB_URL/route/healthz"

# Downloads a release's purser.wasm into module/ and checks its sha256 ("latest" for the latest).
# Returns 1 when the file or its checksum cannot be fetched or verified: nothing stale is left to publish.
download() {
    rm -f module/purser.wasm module/purser.wasm.sha256
    if [ "$1" = "latest" ]; then
        base="https://github.com/$REPO/releases/latest/download"
    else
        base="https://github.com/$REPO/releases/download/$1"
    fi
    echo "Downloading $base/purser.wasm"
    curl -fL --retry 3 -o module/purser.wasm "$base/purser.wasm" || { echo "Download of $1 failed." >&2; rm -f module/purser.wasm; return 1; }
    curl -fsL --retry 3 -o module/purser.wasm.sha256 "$base/purser.wasm.sha256" || { echo "No checksum file for $1." >&2; rm -f module/purser.wasm; return 1; }
    if command -v sha256sum >/dev/null 2>&1; then
        (cd module && sha256sum -c purser.wasm.sha256) || { rm -f module/purser.wasm; return 1; }
    elif command -v shasum >/dev/null 2>&1; then
        (cd module && shasum -a 256 -c purser.wasm.sha256) || { rm -f module/purser.wasm; return 1; }
    else
        echo "No sha256sum / shasum to check the download." >&2
        rm -f module/purser.wasm
        return 1
    fi
}

# remote: the server is not localhost from the CLI container's point of view.
# skip-login: get the owner identity from this server instead of spacetimedb.com.
publish() {
    # shellcheck disable=SC2086
    docker compose run --rm $TTY_FLAG cli publish \
        --server "$SERVER_URL" \
        --bin-path /module/purser.wasm \
        --yes=remote,skip-login \
        "$DB"
}

# The release the database runs: /healthz "build" (a tag or "dev"), "v<version>" for releases
# before "build" existed, "new" when the server says there is no such database. Returns 1 (with
# the reason) when the server does not answer or the database gives no report: never "new".
database_build() {
    code="$(curl -s -o /dev/null -w '%{http_code}' "$DB_URL" || true)"
    case "$code" in
        404) printf 'new'; return 0 ;;
        200) ;;
        *) echo "SpacetimeDB on 127.0.0.1:$PORT gave no answer about '$DB' (HTTP ${code:-none}): is SPACETIMEDB_PORT right?" >&2; return 1 ;;
    esac
    # A stopped worker answers 503 with the same report.
    report="$(curl -sS "$HEALTHZ" 2>/dev/null || true)"
    case "$report" in
        *'"version"'*) ;;
        *) echo "'$DB' gave no /healthz report: is it a Purser database?" >&2; return 1 ;;
    esac
    build="$(printf '%s' "$report" | sed -n 's/.*"build"[[:space:]]*:[[:space:]]*"\([^"]*\)".*/\1/p')"
    if [ -z "$build" ]; then
        build="v$(printf '%s' "$report" | sed -n 's/.*"version"[[:space:]]*:[[:space:]]*"\([^"]*\)".*/\1/p')"
    fi
    printf '%s' "$build"
}

# Tags of the published releases (no drafts, no pre-releases), oldest first.
published() {
    curl -fsSL --retry 3 -H "Accept: application/vnd.github+json" "https://api.github.com/repos/$REPO/releases?per_page=100" |
        awk '/^    "tag_name"/ { if (tag != "" && !skip) print tag; tag = $2; gsub(/[",]/, "", tag); skip = 0 }
             /^    "(draft|prerelease)": true/ { skip = 1 }
             END { if (tag != "" && !skip) print tag }' |
        grep -E '^v?[0-9]+\.[0-9]+\.[0-9]+$' | sort -V
}

# version_lt A B: A is an older version than B (v prefixes ignored).
version_lt() {
    a="${1#v}"; b="${2#v}"
    [ "$a" != "$b" ] && [ "$(printf '%s\n%s\n' "$a" "$b" | sort -V | head -n 1)" = "$a" ]
}

mkdir -p module
docker compose up -d --wait spacetimedb

CURRENT=""
if [ -z "$WASM" ]; then
    CURRENT="$(database_build)" || exit 1
fi

if [ -n "$WASM" ]; then
    cp "$WASM" module/purser.wasm
    rm -f module/purser.wasm.sha256
    echo "Using $WASM"
    publish
elif [ "$CURRENT" = "new" ]; then
    # A new database: the release asked for, as is.
    download "$RELEASE" || exit 1
    publish
else
    if [ "$CURRENT" = "dev" ]; then
        echo "'$DB' runs a build that is not a release (build: dev): publish a module with --wasm," >&2
        echo "or give it a temporary migration: python tools/migration.py generate --db <server>/$DB" >&2
        exit 2
    fi
    TAGS="$(published)"
    [ -n "$TAGS" ] || { echo "Could not list the releases of $REPO." >&2; exit 1; }
    if [ "$RELEASE" = "latest" ]; then
        TARGET="$(printf '%s\n' "$TAGS" | tail -n 1)"
    else
        # The tag as published, whether --release was given with its v or without.
        TARGET=""
        for t in $TAGS; do [ "${t#v}" = "${RELEASE#v}" ] && TARGET="$t"; done
        [ -n "$TARGET" ] || { echo "$RELEASE is not a published release of $REPO." >&2; exit 1; }
    fi
    if version_lt "$CURRENT" "v$CHAIN_START"; then
        echo "'$DB' runs $CURRENT, older than v$CHAIN_START, where in-place upgrades start." >&2
        echo "Back up, publish with --delete-data, restore: see docs/self-hosting.md (backup.py)." >&2
        exit 2
    fi
    STEPS=""
    for t in $TAGS; do
        if version_lt "$CURRENT" "$t" && ! version_lt "$TARGET" "$t"; then STEPS="$STEPS $t"; fi
    done
    if [ -z "$STEPS" ]; then
        echo "'$DB' runs $CURRENT: nothing to do for $TARGET."
        exit 0
    fi
    echo "'$DB' runs $CURRENT. Steps to $TARGET:$STEPS"
    echo "(Back up the stdb-server volume first if you have not: docs/self-hosting.md.)"
    for t in $STEPS; do
        if ! download "$t" || ! publish; then
            echo "Stopped before $t: '$DB' is on $CURRENT (whole and running). Run ./publish.sh again to continue." >&2
            exit 1
        fi
        now="$(database_build)" || now="unknown"
        if [ "$now" != "$t" ]; then
            echo "After publishing $t, '$DB' reports build '$now'. Stopped: run ./publish.sh again to continue." >&2
            exit 1
        fi
        CURRENT="$t"
        echo "'$DB' runs $t."
    done
fi

cat <<EOF

Published '$DB'.
  Admin page (on this host or through an SSH tunnel):
    http://localhost:$PORT/v1/database/$DB/route/admin
  Owner token for the sign-in:
    ./publish.sh --token
  Billing API base URL for the stores and the Unity config (with the Caddy proxy):
    https://<BILLING_DOMAIN>/v1/database/$DB/route
EOF
