#!/bin/sh
# Builds dist/Puzil-<version>-<arch>.AppImage, signed with PUZIL_UPDATE_KEY_FILE if set (acorn's tools/linux/appimage.sh).
exec "$(dirname "$0")/../acorn.sh" linux/appimage.sh "$@"
