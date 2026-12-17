#!/usr/bin/env bash
# Makes the screenshots in docs/screenshots (and docs/screenshot.png, the
# screenshot of the website) from the screenshots test: the
# light pages, 2160 pixels wide. The AppStream metadata (Flathub and other
# app stores) links to them on the website.
# It needs ImageMagick (brew install imagemagick).
#
#   scripts/store-screenshots.sh
set -euo pipefail

cd "$(dirname "$0")/.."
cargo test -p drivecraft screenshots -- --ignored
for page in overview add-account account-folders activity; do
    magick "target/screenshots/$page-light.png" -strip "docs/screenshots/$page.png"
done
# The screenshot of the website (docs/index.html).
cp docs/screenshots/overview.png docs/screenshot.png
ls -l docs/screenshots docs/screenshot.png
