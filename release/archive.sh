#!/bin/sh
# Упаковать собранную команду: release/archive.sh 0.1.0 aarch64-apple-darwin
# Архив и его sha256 ложатся в target/dist.
set -eu
cd "$(dirname "$0")/.."

name="dzyga-$1-$2"
dist=target/dist
rm -rf "$dist"
mkdir -p "$dist/$name"
cp "target/$2/release/dzyga" README.md LICENSE-MIT LICENSE-APACHE "$dist/$name"
tar -C "$dist" -czf "$dist/$name.tar.gz" "$name"
rm -r "${dist:?}/$name"
cd "$dist"
shasum -a 256 "$name.tar.gz" > "$name.tar.gz.sha256"
