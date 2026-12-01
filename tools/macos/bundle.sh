#!/bin/sh
# Builds dist/Puzil.app and dist/Puzil-<version>.zip (acorn's tools/macos/bundle.sh; settings in acorn-app.env).
exec "$(dirname "$0")/../acorn.sh" macos/bundle.sh "$@"
