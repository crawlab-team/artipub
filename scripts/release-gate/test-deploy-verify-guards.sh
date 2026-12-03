#!/usr/bin/env bash
set -euo pipefail

repo_root=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/../.." && pwd)
test_root=$(mktemp -d)
trap 'rm -rf -- "$test_root"' EXIT

mkdir -p "$test_root/bin" "$test_root/home"
cat > "$test_root/bin/gh" <<'GH'
#!/usr/bin/env bash
touch -- "$GH_CALLED_MARKER"
exit 99
GH
chmod +x "$test_root/bin/gh"

set +e
PATH="$test_root/bin:$PATH" \
HOME="$test_root/home" \
GH_CALLED_MARKER="$test_root/gh-called" \
    bash "$repo_root/scripts/deploy-verify.sh" --run-id 12345 --origin https://example.invalid --repo attacker/kirzner \
    2>"$test_root/stderr"
status=$?
set -e

[[ $status == 1 ]] || { printf 'Expected exit 1, got %s\n' "$status" >&2; exit 1; }
grep -Fq 'Promotion refused: production requires --repo onsager-ai/kirzner' "$test_root/stderr" || {
    cat "$test_root/stderr" >&2
    printf 'Expected production repository refusal\n' >&2
    exit 1
}
[[ ! -e $test_root/gh-called ]] || { printf 'gh was called before refusal\n' >&2; exit 1; }
if find "$test_root/home" -mindepth 1 -print -quit | grep -q .; then
    printf 'The temporary HOME was modified before refusal\n' >&2
    exit 1
fi

printf 'deploy-verify guard checks passed\n'
