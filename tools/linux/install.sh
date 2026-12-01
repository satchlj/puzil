#!/bin/sh
# Builds Puzil and installs it for the current user; PREFIX=/usr/local for everyone (acorn's tools/linux/install.sh).
exec "$(dirname "$0")/../acorn.sh" linux/install.sh "$@"
