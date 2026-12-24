#!/bin/sh
# Lets the engine and the model work out the same cases and compares every word. The number of
# random programs is taken from WMINSPECT_PROGRAMS, and FOLDER is where the files are left.
#
# usage: formal/compare.sh [FOLDER]
set -eu
cd "$(dirname "$0")/.."
folder=${1:-$(mktemp -d)}
folder=$(cd "$folder" && pwd)
WMINSPECT_FORMAL=$folder cargo test --quiet --release --lib cases_for_the_model
(cd formal && lake --quiet build)
formal/.lake/build/bin/wminspect-model < "$folder/cases" > "$folder/model"
if ! cmp "$folder/engine" "$folder/model"; then
    diff "$folder/engine" "$folder/model" | head -n 20
    exit 1
fi
echo "$(grep -c '^look' "$folder/cases") cases, $(wc -l < "$folder/engine") lines the same"
