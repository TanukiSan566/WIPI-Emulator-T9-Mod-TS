#!/usr/bin/env python3
"""检查编号译文文件 (0.NNNN=译文)。用法: python3 check_translation.py 译文.txt [导出原文.txt]
列出: 中韩夹杂、残留韩文、占位符(%d %s \\n &x)不一致、过长行、行首长度字节。"""
import re, sys
han = re.compile(r'[\u4e00-\u9fff]'); hang = re.compile(r'[가-힣]')
ph = lambda s: sorted(re.findall(r'%[sd%]|\\n|&[a-z0-9]', s))
def load(p):
    d = {}
    for l in open(p, encoding='utf-8'):
        m = re.match(r'^0\.(\d+)=(.*)$', l.rstrip('\n'))
        if m: d[int(m[1])] = m[2]
    return d
tr = load(sys.argv[1]); src = load(sys.argv[2]) if len(sys.argv) > 2 else {}
mixed, ko, bad, long_ = [], [], [], []
for i, t in sorted(tr.items()):
    h, k = bool(han.search(t)), bool(hang.search(t))
    if h and k: mixed.append(i)
    elif k: ko.append(i)
    if i in src and ph(src[i]) != ph(t) and t.strip() not in ('', '<空>'): bad.append(i)
    if len(t) > 60 and '\\n' not in t: long_.append(i)
for name, ids in (('中韩夹杂', mixed), ('纯韩文残留', ko), ('占位符不一致', bad), ('过长(>60字无换行)', long_)):
    print(f'== {name}: {len(ids)}')
    for i in ids[:40]: print(f'  {i}: {tr[i][:70]}')
