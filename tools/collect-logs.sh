#!/usr/bin/env bash
# 把各步骤日志合成一个 build.log：前面是错误摘要，后面是完整构建信息。用法: collect-logs.sh <logs目录> <状态>
LOGDIR="${1:-logs}"; STATUS="${2:-unknown}"
OUT="$LOGDIR/build.log"
mkdir -p "$LOGDIR"
ERR_RE='(^|[^a-zA-Z])(error(\[E[0-9]+\])?:|ERROR:|FAILED|panicked at|could not compile|cannot find|unresolved|Exception in|BUILD FAILED|What went wrong|exit code [1-9]|fatal:|No such file)'
{
  echo "################ 构建结果: $STATUS ################"
  echo "时间: $(date -u '+%F %T') UTC    提交: ${GITHUB_SHA:-?}    运行: ${GITHUB_SERVER_URL:-}/${GITHUB_REPOSITORY:-}/actions/runs/${GITHUB_RUN_ID:-}"
  echo
  echo "################ 第一部分：错误 ################"
  found=0
  for f in "$LOGDIR"/[0-9]*.log; do
    [ -f "$f" ] || continue
    hits=$(grep -n -E "$ERR_RE" "$f" | grep -v -i -E 'warning|deprecated|0 errors|--licenses' | head -60)
    if [ -n "$hits" ]; then
      found=1
      echo "---- $(basename "$f") ----"
      echo "$hits" | cut -c1-400
      echo
      echo "  [最后 40 行]"
      tail -n 80 "$f" | grep -v -E '^\[[= ]*\] [0-9]+%|^[0-9]+s$' | tail -n 40 | cut -c1-400 | sed 's/^/  | /'
      echo
    fi
  done
  [ "$found" = 0 ] && echo "(没有匹配到错误关键字)"
  echo "---- 系统是否杀过进程（OOM）----"
  (sudo dmesg 2>/dev/null | grep -i -E 'out of memory|killed process|oom' | tail -n 10) || true
  echo "---- 内存记录（最后 12 条）----"
  tail -n 12 "$LOGDIR/00-memory-monitor.log" 2>/dev/null
  echo "提示: 退出码 143/137 = 进程被系统终止，多半是内存不足或被取消"
  echo
  echo "################ 第二部分：构建信息 ################"
  echo "---- 环境 ----"
  for c in "rustc --version" "cargo --version" "java -version" "gradle --version" "cargo ndk --version"; do
    echo "\$ $c"; (eval "$c" 2>&1 | head -4); done
  echo "ANDROID_HOME=${ANDROID_HOME:-} ANDROID_NDK_HOME=${ANDROID_NDK_HOME:-}"
  echo
  for f in "$LOGDIR"/[0-9]*.log; do
    [ -f "$f" ] || continue
    echo "================ $(basename "$f") ================"
    # 许可证全文等无用刷屏的进度条行去掉
    sed -e 's/\r/\n/g' "$f" | grep -v -E '^\[[= ]*\] [0-9]+%' | cut -c1-600
    echo
  done
} > "$OUT" 2>&1
echo "wrote $OUT ($(wc -l < "$OUT") lines)"
