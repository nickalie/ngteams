#!/usr/bin/env bash
# The report job keeps only the coverage sections of each executable: llvm-cov reads nothing else, and all the
# full executables together are larger than the free disk of a hosted runner. Each bundle goes before the next.
set -euo pipefail
shopt -s nullglob

reduce() {
    local file sections errors
    for file; do
        sections=$(readelf -SW "$file" 2>/dev/null) || continue
        [[ "$sections" == *' __llvm_covmap '* ]] || continue
        # Without the alloc flag, objcopy writes the names next to the maps, not at their load offset.
        if ! errors=$(objcopy --set-section-flags __llvm_prf_names=readonly --only-section=__llvm_prf_names \
            --only-section=__llvm_covfun --only-section=__llvm_covmap "$file" 2>&1); then
            echo "$file: $errors" >&2
            return 1
        fi
    done
}
export -f reduce

inputs=$1
bundles=("$inputs"/coverage-*.tar.zst)
profiles=("$inputs"/profiles-*.tar.zst)
((${#bundles[@]})) || { echo "No coverage bundles in $inputs" >&2; exit 1; }
df -h .
for bundle in "${bundles[@]}"; do
    members=$(mktemp)
    tar -I 'zstd --long=30' -xvf "$bundle" > "$members"
    # Cargo hard-links some executables under a second name; two objcopy runs on one inode corrupt it.
    declare -A inodes=()
    files=()
    while IFS= read -r member; do
        [[ -f "$member" && ! -L "$member" ]] || continue
        inode=$(stat -c %i -- "$member")
        [[ -v "inodes[$inode]" ]] && continue
        inodes[$inode]=1
        files+=("$member")
    done < "$members"
    if ((${#files[@]})); then
        printf '%s\0' "${files[@]}" | xargs -0 -n 16 -P 4 bash -c 'reduce "$@"' reduce
    fi
    rm -- "$bundle" "$members"
    echo "$bundle: $(df -h --output=avail . | tail -1) free"
done
if ((${#profiles[@]})); then
    printf '%s\0' "${profiles[@]}" | xargs -0 -P 4 -I '{}' tar -I 'zstd --long=30' -xf '{}'
    rm -- "${profiles[@]}"
fi
df -h .
