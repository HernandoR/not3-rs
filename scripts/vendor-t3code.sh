#!/usr/bin/env bash
# Snapshot upstream T3 Code onto the vendor/t3code branch, as one commit per upstream release.
#
#   scripts/vendor-t3code.sh <upstream clone> <ref>
#
# The snapshot holds only the paths in scripts/vendor-t3code.paths, unchanged from upstream. Merge
# the branch into a feature branch afterwards (`git merge vendor/t3code`): git then three-way
# merges upstream's changes since the previous snapshot into the copied UI. See
# docs/developer/copied-ui.md ("Syncing with upstream").
#
# The commit is built with a temporary index; the working tree and current branch are untouched.
set -euo pipefail

if [[ $# -ne 2 ]]; then
  echo "usage: $0 <upstream clone> <ref>" >&2
  exit 2
fi
upstream=$1
ref=$2
branch=vendor/t3code
repo=$(git rev-parse --show-toplevel)
manifest="$repo/scripts/vendor-t3code.paths"

sha=$(git -C "$upstream" rev-parse --verify "$ref^{commit}")
describe=$(git -C "$upstream" describe --tags --exact-match "$sha" 2>/dev/null || echo "${sha:0:12}")

includes=() excludes=() maps=()
while IFS= read -r line; do
  line=${line%%#*}
  line=$(echo "$line" | xargs)
  [[ -z $line ]] && continue
  if [[ $line == !* ]]; then
    excludes+=("${line#!}")
  elif [[ $line == *" => "* ]]; then
    maps+=("$line")
  else
    includes+=("$line")
  fi
done <"$manifest"

export_dir=$(mktemp -d)
index=$(mktemp)
trap 'rm -rf "$export_dir" "$index"' EXIT

# A path upstream deleted is left out of the snapshot, so the merge deletes it here too.
candidates=("${includes[@]}")
for map in "${maps[@]}"; do candidates+=("${map%% => *}"); done
sources=()
for source in "${candidates[@]}"; do
  if [[ -n $(git -C "$upstream" ls-tree --name-only "$sha" -- "$source") ]]; then
    sources+=("$source")
  else
    echo "warning: upstream $describe has no $source; remove it from the manifest after this sync" >&2
  fi
done

git -C "$upstream" archive "$sha" -- "${sources[@]}" | tar -x -C "$export_dir"
for exclude in "${excludes[@]}"; do rm -rf "${export_dir:?}/$exclude"; done
for map in "${maps[@]}"; do
  from=${map%% => *} to=${map##* => }
  [[ -e $export_dir/$from ]] || continue
  mkdir -p "$(dirname "$export_dir/$to")"
  mv "$export_dir/$from" "$export_dir/$to"
done
# Remove directories a mapping emptied (apps/server/... when only one file was taken from it).
find "$export_dir" -mindepth 1 -type d -empty -delete

rm -f "$index"
GIT_INDEX_FILE=$index git --work-tree="$export_dir" add -A -f .
tree=$(GIT_INDEX_FILE=$index git write-tree)

parent_args=()
if parent=$(git rev-parse --verify --quiet "refs/heads/$branch"); then
  if [[ $(git rev-parse "$parent^{tree}") == "$tree" ]]; then
    echo "$branch already holds $describe"
    exit 0
  fi
  parent_args=(-p "$parent")
fi

commit=$(git commit-tree "$tree" "${parent_args[@]}" -m "vendor(t3code): $describe" -m "Upstream commit: $sha")
git update-ref "refs/heads/$branch" "$commit" ${parent:+"$parent"}
echo "$branch -> ${commit:0:12} (t3code $describe)"
