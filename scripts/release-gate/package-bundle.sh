#!/usr/bin/env bash
set -euo pipefail
root=$(git rev-parse --show-toplevel)
cd "$root"
[[ -x target/release/kirzner && -s frontend/dist/index.html && -s THIRD_PARTY_NOTICES.md ]] || { echo 'Release inputs are missing' >&2; exit 1; }
chmod 755 target/release/kirzner
stage=$(mktemp -d)
trap 'rm -rf "$stage"' EXIT
install -m 755 target/release/kirzner "$stage/kirzner"
install -m 644 THIRD_PARTY_NOTICES.md "$stage/THIRD_PARTY_NOTICES.md"
cp -a frontend/dist "$stage/dist"
LC_ALL=C tar --sort=name --mtime='UTC 1970-01-01' --owner=0 --group=0 --numeric-owner -C "$stage" -cf - kirzner THIRD_PARTY_NOTICES.md dist | gzip -n > kirzner-release.tar.gz
bundle_sha256=$(sha256sum kirzner-release.tar.gz | cut -d' ' -f1)
binary_sha256=$(sha256sum "$stage/kirzner" | cut -d' ' -f1)
printf '%s  %s\n' "$bundle_sha256" kirzner-release.tar.gz > kirzner-release.tar.gz.sha256
node --input-type=module - "$bundle_sha256" "$binary_sha256" "$(git rev-parse HEAD)" <<'NODE'
import { readFile, writeFile } from 'node:fs/promises'
const [bundle_sha256, binary_sha256, build_commit] = process.argv.slice(2)
const index = await readFile('frontend/dist/index.html', 'utf8')
const files = [...index.matchAll(/src="\/assets\/(index-[^"]+\.js)"/g)].map(match => match[1])
if (files.length !== 1) throw new Error(`Expected one dist entry bundle, found ${files.length}`)
await writeFile('build-meta.json', JSON.stringify({ build_commit, bundle_sha256, binary_sha256, dist_index_bundle: files[0] }, null, 2) + '\n')
NODE
