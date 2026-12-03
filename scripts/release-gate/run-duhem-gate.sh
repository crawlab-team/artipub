#!/usr/bin/env bash
set -euo pipefail
root=$(git rev-parse --show-toplevel); cd "$root"
: "${DUHEM_BIN:?DUHEM_BIN must point to pinned Duhem}"
: "${DUHEM_SIDECAR_DIR:?Duhem browser sidecar missing}"
work=$(mktemp -d); pids=()
cleanup() { local result=$?; for pid in "${pids[@]}"; do kill "$pid" 2>/dev/null || true; wait "$pid" 2>/dev/null || true; done; rm -rf "$work"; exit "$result"; }
trap cleanup EXIT
mkdir -p duhem-evidence; stage="$work/release"; mkdir -p "$stage"
tar -tzf kirzner-release.tar.gz | while IFS= read -r member; do [[ $member != /* && "/$member/" != *"/../"* ]] || { echo "Unsafe archive member: $member" >&2; exit 1; }; done
tar -tvzf kirzner-release.tar.gz | while IFS= read -r entry; do [[ ${entry:0:1} != l && ${entry:0:1} != h ]] || { echo "Links are not allowed in release bundle: $entry" >&2; exit 1; }; done
tar -xzf kirzner-release.tar.gz -C "$stage"
[[ -x $stage/kirzner && -s $stage/dist/index.html ]]
KIRZNER_DATA_DIR="$work/data-360-light" KIRZNER_FRONTEND_DIR="$stage/dist" KIRZNER_PORT=4317 "$stage/kirzner" >duhem-evidence/server-360-light.log 2>&1 & pids+=("$!")
KIRZNER_DATA_DIR="$work/data-360-dark" KIRZNER_FRONTEND_DIR="$stage/dist" KIRZNER_PORT=4318 "$stage/kirzner" >duhem-evidence/server-360-dark.log 2>&1 & pids+=("$!")
KIRZNER_DATA_DIR="$work/data-390-light" KIRZNER_FRONTEND_DIR="$stage/dist" KIRZNER_PORT=4319 "$stage/kirzner" >duhem-evidence/server-390-light.log 2>&1 & pids+=("$!")
KIRZNER_DATA_DIR="$work/data-390-dark" KIRZNER_FRONTEND_DIR="$stage/dist" KIRZNER_PORT=4320 "$stage/kirzner" >duhem-evidence/server-390-dark.log 2>&1 & pids+=("$!")
curl --fail --silent --show-error --retry 30 --retry-connrefused --retry-delay 0 http://127.0.0.1:4317/api/health >/dev/null
curl --fail --silent --show-error --retry 30 --retry-connrefused --retry-delay 0 http://127.0.0.1:4318/api/health >/dev/null
curl --fail --silent --show-error --retry 30 --retry-connrefused --retry-delay 0 http://127.0.0.1:4319/api/health >/dev/null
curl --fail --silent --show-error --retry 30 --retry-connrefused --retry-delay 0 http://127.0.0.1:4320/api/health >/dev/null
status=0
"$DUHEM_BIN" run --file qa/kirzner-release-gate.vd.yml --no-env-file --db "$work/duhem.db" --reporter json --capture always \
  --inputs url_360_light=http://127.0.0.1:4317 --inputs url_360_dark=http://127.0.0.1:4318 \
  --inputs url_390_light=http://127.0.0.1:4319 --inputs url_390_dark=http://127.0.0.1:4320 \
  >duhem-evidence/verdict.json || status=$?
run_id=$(node -e 'const x=JSON.parse(require("fs").readFileSync(process.argv[1]));process.stdout.write(x.run_id||"")' "$PWD/duhem-evidence/verdict.json")
[[ $run_id =~ ^[0-9A-HJKMNP-TV-Z]{26}$ ]] || { echo 'Duhem returned invalid run_id' >&2; exit 1; }
"$DUHEM_BIN" export "$run_id" --db "$work/duhem.db" --out "$work/export"
cp "$work/export/events.jsonl" duhem-evidence/events.jsonl
node scripts/release-gate/validate-duhem-evidence.mjs duhem-evidence/verdict.json "$work/export" duhem-evidence "$status"
printf 'duhem_run_id=%s\nduhem_verdict=pass\n' "$run_id" >> "${GITHUB_OUTPUT:-/dev/null}"
