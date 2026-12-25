#!/usr/bin/env bash
# Build gh-as in release mode and install it as a COPY (never a symlink into this checkout) in a bin directory on PATH
# (default ~/.local/bin): the installed file does not change with the checkout.
# Git runs gh-as for every repo that `gh-as --setup-repo` set up, by the path of the installed file. So that path must
# hold a whole program at every moment: the build goes into a folder beside it, and one rename puts the finished file
# in place. The rename also replaces a symlink (up to 0.3.0 gh-as was a script, installed as one) and not its target.
set -euo pipefail
bin="${1:-$HOME/.local/bin}"; mkdir -p "$bin"
bin="$(cd "$bin" && pwd)"
here="$(cd "$(dirname "$0")" && pwd)"
# Baked in so that `gh-as --version` names the commit it was built from, and that commit's date.
sha=$(git -C "$here" rev-parse --short HEAD 2>/dev/null || echo unknown)
if [ -n "$(git -C "$here" status --porcelain 2>/dev/null)" ]; then sha="$sha-dirty"; fi
date=$(git -C "$here" log -1 --format=%cd --date=short 2>/dev/null || date +%Y-%m-%d)
stage="$(mktemp -d "$bin/.gh-as.XXXXXX")"
trap 'rm -rf "$stage"' EXIT
# The PATH entry keeps cargo from a warning that the folder of the build is not on PATH.
(cd "$here" && PATH="$PATH:$stage/bin" GH_AS_BUILD_SHA="$sha" GH_AS_BUILD_DATE="$date" \
  cargo install --path . --root "$stage" --locked --quiet)
"$stage/bin/gh-as" --version > /dev/null
mv -f "$stage/bin/gh-as" "$bin/gh-as"
echo "installed $bin/gh-as (copy, built from $sha): $("$bin/gh-as" --version)"
