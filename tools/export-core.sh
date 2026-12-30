#!/usr/bin/env bash
# 把 ../wie 里的当前内容（含你的改动）重新写回 core/overlay、core/patches、core/VERSION。
set -euo pipefail
ROOT=$(cd "$(dirname "$0")/.." && pwd)
cd "$ROOT/../wie"
if git grep -qE '^(<<<<<<< |>>>>>>> )' -- '*.rs' '*.toml'; then
  echo "还有没解决的冲突标记，先解决再导出。" >&2; exit 1
fi
git add -A
rm -rf "$ROOT/core/overlay" "$ROOT/core/patches"
mkdir -p "$ROOT/core/overlay" "$ROOT/core/patches"
# Cargo.lock 不导出；全新文件进 overlay
git diff --cached --no-renames --name-only --diff-filter=A core-base -- . ':!Cargo.lock' | while read -r f; do
  mkdir -p "$ROOT/core/overlay/$(dirname "$f")"; git show ":$f" > "$ROOT/core/overlay/$f"
done
git diff --cached --no-renames --name-only --diff-filter=MD core-base -- . ':!Cargo.lock' | while read -r f; do
  g=$(awk -v f="$f" '$2 == f { print $1; exit }' "$ROOT/core/groups.txt")
  git diff --cached --full-index core-base -- "$f" >> "$ROOT/core/patches/${g:-90-other}.patch"
done
cp .git/core-version "$ROOT/core/VERSION"
echo "已导出到 core/ (内核 $(cat "$ROOT/core/VERSION"))"
