#!/usr/bin/env bash
# 升级内核。用法: tools/update-core.sh [版本标签]   不写版本 = 上游最新的 v* 标签
# 没冲突：自动导出到 core/。有冲突：在 ../wie 里解决，然后运行 tools/export-core.sh。
set -euo pipefail
ROOT=$(cd "$(dirname "$0")/.." && pwd)
UPSTREAM=${WIE_UPSTREAM:-https://github.com/dlunch/wie.git}
OLD=$(tr -d ' \r\n' < "$ROOT/core/VERSION")
NEW=${1:-$(git ls-remote --tags --refs "$UPSTREAM" 'v*' | sed 's#.*refs/tags/##' | sort -V | tail -1)}
if [ "$OLD" = "$NEW" ]; then echo "已经是 $NEW，不用升级。"; exit 0; fi
echo "内核 $OLD -> $NEW"
bash "$ROOT/tools/setup-core.sh" --force
cd "$ROOT/../wie"
CUSTOM=$(git rev-parse HEAD)
git fetch -q --depth 1 "$UPSTREAM" "refs/tags/$NEW:refs/tags/$NEW"
git checkout -q --detach "$NEW"
git tag -f core-base HEAD >/dev/null
echo "$NEW" > .git/core-version
# jvm 版本跟着新内核走
JVMVER=$(awk '/^name = "jvm"$/ { getline; gsub(/.*= "|"/, ""); print; exit }' Cargo.lock)
rm -rf ../jvm && mkdir -p ../jvm
curl -sSfL "https://static.crates.io/crates/jvm/jvm-$JVMVER.crate" | tar xz -C ../jvm --strip-components=1
(cd ../jvm && git init -q && git apply -p2 --whitespace=nowarn "$ROOT/core/jvm.patch" && rm -rf .git) \
  || { echo "jvm $JVMVER 套不上 core/jvm.patch，需要人工处理。" >&2; exit 3; }
if git -c user.name=wipi -c user.email=wipi@localhost cherry-pick "$CUSTOM" >/dev/null 2>&1; then
  bash "$ROOT/tools/export-core.sh"
  echo "无冲突升级完成。接着编译验证: cd rust && cargo test -p wipi_translate -p wipi_core -- --test-threads=1"
else
  echo "有冲突，需要人工解决的文件:"
  git diff --name-only --diff-filter=U | sed 's/^/  /'
  echo "在 ../wie 里改好后运行 tools/export-core.sh"
  exit 2
fi
