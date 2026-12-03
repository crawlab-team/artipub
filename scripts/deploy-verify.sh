#!/bin/bash
set -euo pipefail

usage() {
    printf '%s\n' \
        'Usage: deploy-verify.sh --run-id ID --origin https://HOST[:PORT] [options]' \
        '       deploy-verify.sh --rollback BACKUP_DIR [--origin https://HOST[:PORT]] [--bin-path PATH] [--web-dir DIR] [--service UNIT]' \
        'Deploy options (defaults):' \
        '  --repo OWNER/NAME   onsager-ai/kirzner (override allowed only with --restart-cmd)' \
        '  --bin-path PATH     $HOME/.local/bin/kirzner' \
        '  --web-dir DIR       $HOME/.local/share/kirzner-web/dist' \
        '  --backup-root DIR   $HOME/.local/state/kirzner/rollbacks' \
        '  --service UNIT      kirzner.service (systemd user unit)' \
        '  --data-dir DIR      $HOME/.local/share/kirzner (read-only SQLite check)' \
        '  --restart-cmd PATH  Absolute executable for a disposable instance' \
        '  --allow-branch NAME Permit push, workflow_dispatch, or pull_request on NAME with --restart-cmd' \
        'Deploy expects an existing binary and dist directory. Rollback restores those files and restarts the unit.' \
        'Provide --origin with --rollback to verify the restored release over HTTP.'
}

die() {
    printf 'Error: %s\n' "$*" >&2
    exit 1
}

run_id=
origin=
repo=onsager-ai/kirzner
bin_path="${HOME}/.local/bin/kirzner"
web_dir="${HOME}/.local/share/kirzner-web/dist"
backup_root="${HOME}/.local/state/kirzner/rollbacks"
service=kirzner.service
data_dir="${HOME}/.local/share/kirzner"
restart_cmd=
allow_branch=
bin_explicit=0; web_explicit=0; backup_explicit=0; data_explicit=0
rollback_dir=

while (( $# )); do
    case "$1" in
        -h|--help) usage; exit 0 ;;
        --run-id|--origin|--repo|--bin-path|--web-dir|--backup-root|--service|--data-dir|--rollback|--restart-cmd|--allow-branch)
            [[ $# -ge 2 && -n $2 && $2 != --* ]] || die "Missing value for $1"
            case "$1" in
                --run-id) run_id=$2 ;;
                --origin) origin=$2 ;;
                --repo) repo=$2 ;;
                --bin-path) bin_path=$2; bin_explicit=1 ;;
                --web-dir) web_dir=$2; web_explicit=1 ;;
                --backup-root) backup_root=$2; backup_explicit=1 ;;
                --service) service=$2 ;;
                --data-dir) data_dir=$2; data_explicit=1 ;;
                --rollback) rollback_dir=$2 ;;
                --restart-cmd) restart_cmd=$2 ;;
                --allow-branch) allow_branch=$2 ;;
            esac
            shift 2
            ;;
        *) die "Unknown option: $1" ;;
    esac
done

disposable=0
if [[ -n $restart_cmd ]]; then
    [[ $restart_cmd == /* && -f $restart_cmd && -x $restart_cmd ]] || die '--restart-cmd must be an absolute executable file'
    [[ $bin_explicit == 1 && $web_explicit == 1 && $backup_explicit == 1 && $data_explicit == 1 ]] || die '--restart-cmd requires explicit --bin-path, --web-dir, --backup-root, and --data-dir'
    disposable=1
elif [[ -n $allow_branch ]]; then
    die '--allow-branch is allowed only with --restart-cmd'
fi
[[ $repo =~ ^[A-Za-z0-9._-]+/[A-Za-z0-9._-]+$ ]] || die 'Invalid --repo (expected OWNER/NAME)'
if (( ! disposable )); then
    [[ $repo == onsager-ai/kirzner ]] || die 'Promotion refused: production requires --repo onsager-ai/kirzner'
fi
if [[ -n $rollback_dir ]]; then
    [[ -z $run_id ]] || die 'Use --rollback separately from --run-id'
    rollback_dir=$(realpath -m -- "$rollback_dir")
else
    [[ $run_id =~ ^[0-9]+$ ]] || die 'Provide a numeric --run-id'
    backup_root=$(realpath -m -- "$backup_root")
    [[ $backup_root != /tmp && $backup_root != /tmp/* ]] || { (( disposable )) || die 'Choose a persistent --backup-root outside /tmp'; }
fi
if [[ -n $origin ]]; then
    if (( disposable )); then
        [[ $origin =~ ^http://127[.]0[.]0[.]1:[0-9]+/?$ ]] || die 'Disposable --origin must be http://127.0.0.1:<port>'
    else
        [[ $origin =~ ^https://[^/?#@[:space:]]+/?$ ]] || die 'Provide an HTTPS --origin without a path or credentials'
    fi
    origin=${origin%/}
elif [[ -z $rollback_dir ]]; then die 'Provide --origin'; fi

[[ ! -L $bin_path && ! -L ${web_dir%/} ]] || die 'Target paths must not be symbolic links'
bin_path=$(realpath -m -- "$bin_path"); web_dir=$(realpath -m -- "$web_dir")
data_dir=$(realpath -m -- "$data_dir")
backup_root=$(realpath -m -- "$backup_root")
[[ $web_dir != / && $bin_path != "$web_dir" && $bin_path != "$web_dir/"* ]] || die 'Use separate paths for the binary and dist directory'
if (( disposable )); then
    live_paths=("$HOME/.local/bin/kirzner" "$HOME/.local/share/kirzner-web/dist" "$HOME/.local/state/kirzner/rollbacks" "$HOME/.local/share/kirzner")
    targets=("$bin_path" "$web_dir" "$backup_root" "$data_dir")
    if [[ -n $rollback_dir ]]; then targets+=("$rollback_dir"); fi
    for target in "${targets[@]}"; do for live in "${live_paths[@]}"; do
        live=$(realpath -m -- "$live")
        [[ $target != / && $target != "$live" && $target != "$live/"* && $live != "$target/"* ]] || die "Disposable target overlaps live path: $target"
    done; done
else
    [[ -z $allow_branch ]] || die '--allow-branch is not valid in production mode'
fi
if [[ -n $rollback_dir ]]; then
    [[ $rollback_dir != "$web_dir" && $rollback_dir != "$web_dir/"* ]] || die 'The backup must be outside the target dist directory'
    [[ -f $rollback_dir/manifest && -f $rollback_dir/kirzner && -s $rollback_dir/kirzner && -f $rollback_dir/dist/index.html && -s $rollback_dir/dist/index.html ]] || die "Incomplete backup: $rollback_dir"
else
    [[ $backup_root != "$web_dir" && $backup_root != "$web_dir/"* ]] || die 'The backup root must be outside the target dist directory'
fi

restart_service() {
    if (( disposable )); then
        "$restart_cmd" || return
    else
        systemctl --user restart -- "$service" || return
    fi
    if [[ -z $origin ]]; then
        if (( disposable )); then return 0; else systemctl --user is-active --quiet -- "$service"; return; fi
    fi

    local deadline=$((SECONDS + 15)) remaining
    while (( SECONDS < deadline )); do
        if (( ! disposable )); then systemctl --user is-active --quiet -- "$service" || return; fi
        remaining=$((deadline - SECONDS))
        (( remaining > 0 )) || break
        if curl -q --noproxy '*' -fsS --globoff --connect-timeout 2 \
            --max-time "$((remaining < 5 ? remaining : 5))" -o /dev/null -- "$origin/api/health" 2>/dev/null; then
            return 0
        fi
        sleep 0.5
    done
    printf 'Timed out waiting for %s at %s/api/health\n' "$service" "$origin" >&2
    return 1
}

find_bundle() {
    local dist=$1 asset candidate bundle=
    for asset in "$dist"/assets/index-*.js; do
        [[ -f $asset ]] || continue
        candidate=${asset##*/}
        if /usr/bin/grep -Fq -- "src=\"/assets/$candidate\"" "$dist/index.html"; then
            [[ -z $bundle ]] || die "$dist/index.html references multiple entry bundles"
            bundle=$candidate
        fi
    done
    [[ -n $bundle ]] || die "$dist/index.html is missing its index-*.js entry bundle"
    printf '%s\n' "$bundle"
}

routes=(/ /campaigns /monitoring /credentials)
verify_routes() {
    local bundle=$1 route http_status
    for route in "${routes[@]}"; do
        http_status=$(curl -q --noproxy '*' -fsS --globoff --connect-timeout 5 --max-time 20 \
            --output "$web_stage/route.html" --write-out '%{http_code}' -- "$origin$route") || {
            printf 'HTTP request failed for %s\n' "$route" >&2
            return 1
        }
        if [[ $http_status != 200 ]]; then
            printf 'Expected HTTP 200 on %s, got %s\n' "$route" "$http_status" >&2
            return 1
        fi
        if ! /usr/bin/grep -Fq -- "src=\"/assets/$bundle\"" "$web_stage/route.html"; then
            printf '%s does not reference the expected bundle %s\n' "$route" "$bundle" >&2
            return 1
        fi
    done
}

swap_release() {
    local displaced=$1
    mv -fT -- "$bin_stage/kirzner.new" "$bin_path" || return
    if [[ -e $web_dir ]]; then
        mv -T -- "$web_dir" "$web_stage/$displaced" || return
    fi
    mv -T -- "$web_stage/new" "$web_dir" || return
    restart_service
}

restore_release() {
    local saved=$1 restored_bundle
    cp -p -- "$saved/kirzner" "$bin_stage/kirzner.new" || return
    rm -rf -- "$web_stage/new" || return
    cp -a -- "$saved/dist" "$web_stage/new" || return
    swap_release failed || return
    if [[ -n $origin ]]; then
        restored_bundle=$(find_bundle "$saved/dist") || return
        verify_routes "$restored_bundle"
    fi
}

downloads=
bin_stage=
web_stage=
backup_dir=
rollback_command=
locked=0
needs_rollback=0
lock_dir="$bin_path.deploy-lock"

cleanup() {
    local status=$? dir
    trap - EXIT
    trap '' HUP INT TERM
    if (( status != 0 && needs_rollback )); then
        printf 'Deployment failed. Restoring %s\n' "$backup_dir" >&2
        if restore_release "$backup_dir"; then
            printf 'Previous release restored. %s is active.\n' "$service" >&2
        else
            printf 'Automatic rollback failed. Retry with:\n%s\n' "$rollback_command" >&2
        fi
    fi
    for dir in "$downloads" "$bin_stage" "$web_stage"; do
        if [[ -n $dir ]]; then
            rm -rf -- "$dir" || status=1
        fi
    done
    if (( locked )); then
        rmdir -- "$lock_dir" || status=1
    fi
    exit "$status"
}

trap cleanup EXIT
trap 'exit 129' HUP
trap 'exit 130' INT
trap 'exit 143' TERM
umask 077

if [[ -z $rollback_dir ]]; then
    api="repos/$repo/actions/runs/$run_id"
    run_json=$(GH_PROMPT_DISABLED=1 gh api "$api")
    workflow=$(jq -r '.path // ""' <<<"$run_json")
    event=$(jq -r '.event // ""' <<<"$run_json")
    branch=$(jq -r '.head_branch // ""' <<<"$run_json")
    run_ref="refs/heads/$branch"
    run_attempt=$(jq -r '.run_attempt // 0' <<<"$run_json")
    commit_sha=$(jq -r '.head_sha // ""' <<<"$run_json")
    [[ $workflow == .github/workflows/checks.yml && $commit_sha =~ ^[0-9a-f]{40}$ && $run_attempt =~ ^[1-9][0-9]*$ ]] || die 'Promotion refused: run workflow, attempt, or head SHA is invalid'
    if (( disposable )); then
        if [[ -n $allow_branch ]]; then [[ $branch == "$allow_branch" && ( $event == push || $event == workflow_dispatch || $event == pull_request ) ]] || die 'Promotion refused: run branch/event is not allowed';
        else [[ $branch == main && $event == push ]] || die 'Promotion refused: production requires push on main'; fi
    else [[ $event == push && $branch == main ]] || die 'Promotion refused: production requires push on main'; fi
    jobs=$(GH_PROMPT_DISABLED=1 gh api "$api/attempts/$run_attempt/jobs?per_page=100")
    for name in duhem-release-gate browser-journey build-and-test release-bundle; do
        matches=$(jq -c --arg name "$name" '[.jobs[] | select(.name == $name)]' <<<"$jobs")
        count=$(jq 'length' <<<"$matches")
        job_status=$(jq -r '.[0].status // "missing"' <<<"$matches")
        job_conclusion=$(jq -r '.[0].conclusion // "missing"' <<<"$matches")
        if [[ $count != 1 || $job_status != completed || $job_conclusion != success ]]; then
            job_url=$(jq -r '.[0].html_url // empty' <<<"$matches")
            die "Promotion refused: $name job status=$job_status conclusion=$job_conclusion (${job_url:-https://github.com/$repo/actions/runs/$run_id/attempts/$run_attempt})"
        fi
    done
    [[ $(jq -r '.status' <<<"$run_json") == completed && $(jq -r '.conclusion' <<<"$run_json") == success ]] || die 'Promotion refused: workflow run did not complete successfully'
    artifact_name="kirzner-release-bundle-attempt-$run_attempt"
    artifacts=$(GH_PROMPT_DISABLED=1 gh api "$api/artifacts?per_page=100")
    artifact_id=$(jq -er --arg name "$artifact_name" '
        [.artifacts[] | select(.name == $name)]
        | select(length == 1 and .[0].expired == false)
        | .[0].id | select(type == "number")
    ' <<<"$artifacts") || die "Promotion refused: expected one unexpired $artifact_name artifact"
    downloads=$(mktemp -d)
    GH_PROMPT_DISABLED=1 gh api "repos/$repo/actions/artifacts/$artifact_id/zip" > "$downloads/artifact.zip"
    package_files=(kirzner-release.tar.gz kirzner-release.tar.gz.sha256 release-gate-attestation.json)
    zip_listing=$(unzip -Z1 "$downloads/artifact.zip" | LC_ALL=C sort)
    [[ $zip_listing == "$(printf '%s\n' "${package_files[@]}")" ]] || die 'Promotion refused: unexpected release artifact files'
    mkdir "$downloads/package"
    for file in "${package_files[@]}"; do
        unzip -p "$downloads/artifact.zip" "$file" > "$downloads/package/$file"
    done
    att="$downloads/package/release-gate-attestation.json"
    archive="$downloads/package/kirzner-release.tar.gz"
    [[ -s $att && -s $archive && -s $downloads/package/kirzner-release.tar.gz.sha256 ]] || die 'Promotion refused: release artifact files are incomplete'
    att_json=$(cat "$att")
    jq -e --arg repo "$repo" --arg run "$run_id" --argjson attempt "$run_attempt" --arg sha "$commit_sha" --arg event "$event" --arg ref "$run_ref" \
      '.repo==$repo and .workflow==".github/workflows/checks.yml" and .job=="duhem-release-gate" and .journey_job=="browser-journey" and ((.run_id|tostring)==$run) and .run_attempt==$attempt and .duhem_version=="0.9.7" and .duhem_verdict=="pass" and (.duhem_run_id|test("^[0-9A-HJKMNP-TV-Z]{26}$")) and .event==$event and (if $event == "pull_request" then .head_sha==$sha and (.build_commit|test("^[0-9a-f]{40}$")) and (.ref|test("^refs/pull/[0-9]+/merge$")) and .event=="pull_request" else .build_commit==$sha and .head_sha==$sha and .ref==$ref end)' <<<"$att_json" >/dev/null || die 'Promotion refused: release attestation does not match the qualifying run'
    bundle_hash=$(sha256sum "$archive" | cut -d' ' -f1)
    expected_hash=$(awk 'NR==1 {print $1}' "$downloads/package/kirzner-release.tar.gz.sha256")
    att_hash=$(jq -r '.bundle_sha256 // ""' <<<"$att_json")
    [[ $bundle_hash == "$expected_hash" && $bundle_hash == "$att_hash" ]] || die 'Promotion refused: bundle digest does not match checksum and attestation'
    tar -tzf "$archive" | while IFS= read -r member; do
        [[ $member == kirzner || $member == THIRD_PARTY_NOTICES.md || $member == dist/ || $member == dist/* ]] || die "Unexpected archive member: $member"
        [[ "/$member/" != *"/../"* ]] || die "Unsafe archive member: $member"
    done
    tar -tvzf "$archive" | while IFS= read -r entry; do
        [[ ${entry:0:1} == - || ${entry:0:1} == d ]] || die "Unexpected archive entry type: $entry"
    done
    stage="$downloads/stage"; mkdir -p "$stage"
    tar --no-same-owner --no-same-permissions -xzf "$archive" -C "$stage"
    new_binary="$stage/kirzner"; new_dist="$stage/dist"
    [[ -s $new_binary && -s $new_dist/index.html && -s $stage/THIRD_PARTY_NOTICES.md ]] || die 'Promotion refused: verified bundle contents are incomplete'
    [[ $(sha256sum "$new_binary" | cut -d' ' -f1) == "$(jq -r '.binary_sha256' <<<"$att_json")" ]] || die 'Promotion refused: binary digest mismatch'
    bundle=$(find_bundle "$new_dist")
    [[ $bundle == "$(jq -r '.dist_index_bundle' <<<"$att_json")" ]] || die 'Promotion refused: dist entry bundle mismatch'
fi

mkdir -- "$lock_dir" || die "Could not acquire deployment lock: $lock_dir"
locked=1
bin_stage=$(mktemp -d -- "${bin_path%/*}/.kirzner-deploy.XXXXXXXX")
web_stage=$(mktemp -d -- "${web_dir%/*}/.kirzner-deploy.XXXXXXXX")

if [[ -n $rollback_dir ]]; then
    restore_release "$rollback_dir" || die "Rollback failed. Backup remains at $rollback_dir"
    printf 'Restored %s. %s is active.\n' "$rollback_dir" "$service"
    exit 0
fi

[[ -f $bin_path && -d $web_dir ]] || die 'Deploy requires an existing live binary and dist directory'
install -m 755 -- "$new_binary" "$bin_stage/kirzner.new"
cp -a -- "$new_dist" "$web_stage/new"
binary_sum=$(sha256sum < "$bin_stage/kirzner.new")

timestamp=$(date -u +%Y%m%dT%H%M%S.%NZ)
backup_dir="$backup_root/$timestamp-pre-run-$run_id"
mkdir -p -- "$backup_root"
mkdir -m 700 -- "$backup_dir"
cp -p -- "$bin_path" "$backup_dir/kirzner"
cp -a -- "$web_dir" "$backup_dir/dist"
prior_sum=$(sha256sum < "$backup_dir/kirzner")
script_path=$(realpath -- "${BASH_SOURCE[0]}")
printf -v rollback_command '%q ' /bin/bash "$script_path" --rollback "$backup_dir" \
    --origin "$origin" --bin-path "$bin_path" --web-dir "$web_dir" --service "$service"
if (( disposable )); then rollback_command+=" --backup-root $(printf %q "$backup_root") --data-dir $(printf %q "$data_dir") --restart-cmd $(printf %q "$restart_cmd")"; [[ -z $allow_branch ]] || rollback_command+=" --allow-branch $(printf %q "$allow_branch")"; fi
rollback_command=${rollback_command% }
{
    printf 'Prior binary SHA-256: %s\n' "${prior_sum%% *}"
    for asset in "$backup_dir"/dist/assets/index-*.js; do
        if [[ -f $asset ]]; then
            printf 'Prior bundle: %s\n' "${asset##*/}"
        fi
    done
    printf 'Rollback command: %s\n' "$rollback_command"
} > "$backup_dir/manifest"
chmod 600 -- "$backup_dir/manifest"
printf 'Rollback backup saved at %s\n' "$backup_dir"

needs_rollback=1
swap_release previous || die "Could not install the release or restart $service"

verify_routes "$bundle" || die 'Deploy HTTP verification failed'

help_output=$("$bin_path" campaign-track --help) || die 'campaign-track --help failed'
/usr/bin/grep -Fq -- mark-posted <<< "$help_output" || die 'campaign-track help is missing mark-posted'
help_output=$("$bin_path" campaign-track mark-posted --help) || die 'campaign-track mark-posted --help failed'
/usr/bin/grep -Fq -- mark-posted <<< "$help_output" || die 'mark-posted help is missing mark-posted'

if [[ -f $data_dir/kirzner.sqlite3 ]]; then
python3 - "$data_dir/kirzner.sqlite3" <<'PY'
from pathlib import Path
import sqlite3
import sys

uri = Path(sys.argv[1]).resolve().as_uri() + "?mode=ro"
with sqlite3.connect(uri, uri=True) as db:
    rows = db.execute("""
        SELECT campaign.slug,
               count(post.id) AS posts,
               count(CASE WHEN post.status = 'posted' THEN 1 END) AS posted,
               count(CASE WHEN post.status <> 'posted' THEN 1 END) AS non_posted
        FROM campaigns AS campaign
        LEFT JOIN campaign_posts AS post ON post.campaign_id = campaign.id
        GROUP BY campaign.slug
        ORDER BY campaign.slug
    """)
    for slug, posts, posted, non_posted in rows:
        print(f"Campaign {slug}: posts={posts} posted={posted} non_posted={non_posted}")
PY
fi

needs_rollback=0
printf 'Deployed run %s at %s\nBinary SHA-256: %s\nServed bundle: %s\nVerified HTTP 200: %s\nBackup: %s\nRollback: %s\n' \
    "$run_id" "$commit_sha" "${binary_sum%% *}" "$bundle" "${routes[*]}" "$backup_dir" "$rollback_command"
