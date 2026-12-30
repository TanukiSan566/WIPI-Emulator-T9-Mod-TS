#!/usr/bin/env bash
# 准备内核：按 core/VERSION 下载上游 wie 到仓库同级目录 ../wie，套上我们的定制；同时准备 ../jvm。
# 用法: tools/setup-core.sh [--force]     (--force 会删掉已有的 ../wie 和 ../jvm)
set -euo pipefail
ROOT=$(cd "$(dirname "$0")/.." && pwd)
WIE="$ROOT/../wie"; JVM="$ROOT/../jvm"
VER=$(tr -d ' \r\n' < "$ROOT/core/VERSION")
UPSTREAM=${WIE_UPSTREAM:-https://github.com/dlunch/wie.git}

if [ "${1:-}" = "--force" ]; then rm -rf "$WIE" "$JVM"; fi
if [ -e "$WIE" ] || [ -e "$JVM" ]; then
  echo "已存在 $WIE 或 $JVM。里面有没导出的改动请先运行 tools/export-core.sh；确认不要了再加 --force。" >&2
  exit 1
fi

git -c advice.detachedHead=false clone -q -c core.autocrlf=false --depth 1 --branch "$VER" "$UPSTREAM" "$WIE"
cd "$WIE"
git tag -f core-base HEAD >/dev/null
echo "$VER" > .git/core-version

# 全新文件直接复制；如果上游新版本也有了同名文件，必须人工合并，不能悄悄覆盖
(cd "$ROOT/core/overlay" && find . -type f) | while read -r f; do
  f=${f#./}
  if [ -e "$f" ]; then echo "上游已经有同名文件，需要人工合并: $f" >&2; exit 1; fi
  mkdir -p "$(dirname "$f")"; cp "$ROOT/core/overlay/$f" "$f"
done
for p in "$ROOT"/core/patches/*.patch; do
  echo "套用 $(basename "$p")"
  git apply --whitespace=nowarn "$p"
done
git add -A
git -c user.name=wipi -c user.email=wipi@localhost commit -qm "wipi custom"

if grep -q '^\[patch' Cargo.toml; then
  echo "上游根 Cargo.toml 新增了 [patch] 段，请把它合并进 rust/Cargo.toml。" >&2; exit 1
fi

JVMVER=$(awk '/^name = "jvm"$/ { getline; gsub(/.*= "|"/, ""); print; exit }' Cargo.lock)
mkdir -p "$JVM"
curl -sSfL "https://static.crates.io/crates/jvm/jvm-$JVMVER.crate" | tar xz -C "$JVM" --strip-components=1
# core/jvm.patch 里的路径是 a/jvm/...；去掉前两级后在 jvm 目录里套用
(cd "$JVM" && git init -q && git apply -p2 --whitespace=nowarn "$ROOT/core/jvm.patch" && rm -rf .git)
grep -q set_call_hook "$JVM/src/lib.rs"
echo "完成: wie $VER + 定制, jvm $JVMVER"
