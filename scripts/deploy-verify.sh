#!/bin/bash
set -euo pipefail

usage() {
    printf '%s\n' \
        'Usage: deploy-verify.sh --run-id ID --origin https://HOST[:PORT] [options]' \
        '       deploy-verify.sh --rollback BACKUP_DIR [--origin https://HOST[:PORT]] [--bin-path PATH] [--web-dir DIR] [--service UNIT]' \
        'Deploy options (defaults):' \
        '  --repo OWNER/NAME   onsager-ai/kirzner' \
        '  --bin-path PATH     $HOME/.local/bin/kirzner' \
        '  --web-dir DIR       $HOME/.local/share/kirzner-web/dist' \
        '  --backup-root DIR   $HOME/.local/state/kirzner/rollbacks' \
        '  --service UNIT      kirzner.service (systemd user unit)' \
        '  --data-dir DIR      $HOME/.local/share/kirzner (read-only SQLite check)' \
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
rollback_dir=

while (( $# )); do
    case "$1" in
        -h|--help) usage; exit 0 ;;
        --run-id|--origin|--repo|--bin-path|--web-dir|--backup-root|--service|--data-dir|--rollback)
            [[ $# -ge 2 && -n $2 && $2 != --* ]] || die "Missing value for $1"
            case "$1" in
                --run-id) run_id=$2 ;;
                --origin) origin=$2 ;;
                --repo) repo=$2 ;;
                --bin-path) bin_path=$2 ;;
                --web-dir) web_dir=$2 ;;
                --backup-root) backup_root=$2 ;;
                --service) service=$2 ;;
                --data-dir) data_dir=$2 ;;
                --rollback) rollback_dir=$2 ;;
            esac
            shift 2
            ;;
        *) die "Unknown option: $1" ;;
    esac
done

if [[ -n $rollback_dir ]]; then
    [[ -z $run_id ]] || die 'Use --rollback separately from --run-id'
    rollback_dir=$(realpath -m -- "$rollback_dir")
    [[ -f $rollback_dir/manifest &&
        -f $rollback_dir/kirzner && -s $rollback_dir/kirzner &&
        -f $rollback_dir/dist/index.html && -s $rollback_dir/dist/index.html ]] ||
        die "Incomplete backup: $rollback_dir"
else
    [[ $run_id =~ ^[0-9]+$ ]] || die 'Provide a numeric --run-id'
    backup_root=$(realpath -m -- "$backup_root")
    [[ $backup_root != /tmp && $backup_root != /tmp/* ]] || die 'Choose a persistent --backup-root outside /tmp'
fi
if [[ -z $rollback_dir || -n $origin ]]; then
    [[ $origin =~ ^https://[^/?#@[:space:]]+/?$ ]] || die 'Provide an HTTPS --origin without a path or credentials'
    origin=${origin%/}
fi

[[ ! -L $bin_path && ! -L ${web_dir%/} ]] || die 'Use live paths that are not symbolic links'
bin_path=$(realpath -m -- "$bin_path")
web_dir=$(realpath -m -- "$web_dir")
[[ $web_dir != / && $bin_path != "$web_dir" && $bin_path != "$web_dir/"* ]] ||
    die 'Use separate paths for the binary and dist directory'
if [[ -n $rollback_dir ]]; then
    [[ $rollback_dir != "$web_dir" && $rollback_dir != "$web_dir/"* ]] ||
        die 'The backup must be outside the live dist directory'
else
    [[ $backup_root != "$web_dir" && $backup_root != "$web_dir/"* ]] ||
        die 'The backup root must be outside the live dist directory'
fi

restart_service() {
    systemctl --user restart -- "$service" || return
    if [[ -z $origin ]]; then
        systemctl --user is-active --quiet -- "$service"
        return
    fi

    local deadline=$((SECONDS + 15)) remaining
    while (( SECONDS < deadline )); do
        systemctl --user is-active --quiet -- "$service" || return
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
    run_info=$(GH_PROMPT_DISABLED=1 gh run view "$run_id" --repo "$repo" \
        --json status,conclusion,headSha --jq '[.status, .conclusion, .headSha] | @tsv')
    IFS=$'\t' read -r status conclusion commit_sha <<< "$run_info"
    [[ $status == completed && $conclusion == success && $commit_sha =~ ^[0-9a-f]{40}$ ]] ||
        die "Run $run_id must be completed successfully"
    downloads=$(mktemp -d)
    GH_PROMPT_DISABLED=1 gh run download "$run_id" --repo "$repo" --dir "$downloads" \
        --name kirzner-linux-x86_64 --name kirzner-frontend-dist
    new_binary="$downloads/kirzner-linux-x86_64/kirzner"
    new_dist="$downloads/kirzner-frontend-dist"
    [[ -s $new_binary && -s $new_dist/index.html ]] || die 'Run artifacts are missing the binary or frontend index'
    bundle=$(find_bundle "$new_dist")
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
