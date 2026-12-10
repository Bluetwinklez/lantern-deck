#!/usr/bin/env bash
# Modified from upstream by Bluetwinklez (renamed for Lantern); see NOTICE.
# Stage the Lantern Deck Nightly-only handoff for the Arch packager.
set -euo pipefail

here="$(cd "$(dirname "$0")" && pwd)"
source_tree="$1"
work="$2"
destination="$3"
basename="$4"
stage="$work/$basename"

mkdir -p "$work"
cp -R "$source_tree" "$stage"
mkdir "$stage/bin/.lantern-deck-nightly"
mv "$stage/bin/lantern-deck" "$stage/bin/.lantern-deck-nightly/lantern-deck-bin"
cp "$here/nightly-package-launch.sh" "$stage/bin/lantern-deck"
chmod 755 "$stage/bin/lantern-deck"
tar -C "$work" -czf "$destination/$basename.tar.gz" "$basename"
echo "wrote $destination/$basename.tar.gz"
