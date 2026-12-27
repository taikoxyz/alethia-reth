#!/usr/bin/env bash
#
# All reth crates, including dependencies of the local proof store, must agree
# on the upstream revision. Cargo treats distinct git selectors as distinct types.
set -euo pipefail

# Distinct full source strings of every reth git dependency.
sources=$(grep -oE '^source = "git\+https://github\.com/[A-Za-z0-9_.-]+/reth(\.git)?[?#][^"]*"' Cargo.lock |
    sed -E 's/^source = "(.*)"$/\1/' | sort -u)
count=$(printf '%s' "$sources" | grep -c . || true)

if [ "$count" -ne 1 ]; then
    echo "Error: expected exactly one reth git source in Cargo.lock, found $count:" >&2
    printf '%s\n' "$sources" >&2
    exit 1
fi

if [[ "$sources" != git+https://github.com/paradigmxyz/reth\?* ]] ||
    grep -qE '^source = "git\+https://github\.com/ethereum-optimism/(optimism|reth)(\.git)?[?#]' Cargo.lock; then
    echo "Error: expected upstream paradigmxyz/reth and a local proof store" >&2
    exit 1
fi

# Reth bundles a server-only jsonrpsee fork. Client bindings use the published
# jsonrpsee crate, so restrict the duplicate check to the reth API boundary.
duplicates=$(awk -v reth="$sources" '
    function flush() {
        if (name ~ /^reth(-|$)/) { if (source == reth) in_reth[name] = 1; else other[name] = 1 }
        name = ""; source = ""
    }
    /^\[\[package\]\]/ { flush() }
    /^name = /         { name = $3; gsub(/"/, "", name) }
    /^source = /       { source = $3; gsub(/"/, "", source) }
    END { flush(); for (n in in_reth) if (n in other) print n }
' Cargo.lock | sort)

if [ -n "$duplicates" ]; then
    echo "Error: crates resolved from the reth git source and from another source:" >&2
    printf '%s\n' "$duplicates" >&2
    exit 1
fi

echo "single reth git source in Cargo.lock: $sources"
