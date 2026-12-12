#!/usr/bin/env bash
set -euo pipefail

version=$1
shift
for package in "$@"; do
    if cargo info --registry crates-io "$package@$version" >/dev/null 2>&1; then
        echo "$package $version is already published"
    else
        cargo publish --locked -p "$package"
    fi
done
