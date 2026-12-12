#!/usr/bin/env bash
set -euo pipefail

version=$1
shift
log=$(mktemp)
trap 'rm -f "$log"' EXIT

for package in "$@"; do
    for attempt in {1..12}; do
        if cargo info --registry crates-io "$package@$version" >/dev/null 2>&1; then
            echo "$package $version is already published"
            break
        fi

        if cargo publish --locked --color never -p "$package" >"$log" 2>&1; then
            cat "$log"
            break
        fi
        cat "$log"
        if [[ "$attempt" == 12 ]] || ! grep -Fq 'status 429' "$log"; then
            exit 1
        fi

        retry_date=$(sed -n 's/.*Please try again after \(.* GMT\).*/\1/p' "$log" | head -n 1)
        if [[ -n "$retry_date" ]] && retry_at=$(date -u -d "$retry_date" +%s); then
            delay=$((retry_at - $(date -u +%s) + 10))
            if ((delay < 10)); then delay=10; fi
        else
            delay=120
        fi
        echo "crates.io rate-limited $package. Retrying in $delay seconds."
        sleep "$delay"
    done
done
