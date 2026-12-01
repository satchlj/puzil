#!/bin/sh
# Writes the public tree for a release to $1, default dist/public (acorn's tools/release/snapshot.sh; settings in acorn-release.env).
exec "$(dirname "$0")/../acorn.sh" release/snapshot.sh "$@"
