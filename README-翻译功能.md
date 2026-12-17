# WIPI 模拟器 · 翻译功能（改动说明）

## 两个独立功能
- **机器翻译**：谷歌（默认，免 Key）、微软（免 Key）、DeepL 网页版（免 Key）、DeepL 官方、百度、有道。
- **AI 翻译**：DeepSeek（默认模型 deepseek-chat）、OpenAI（默认 gpt-4o-mini）、自定义 OpenAI 兼容接口。
- 设置 → 翻译 → 「使用哪一种」选其一；两者各有设置页。主翻译失败时可自动退回免 Key 机器翻译。

## 每个游戏单独的文件（`games/<id>/data/translate/`）
| 文件 | 内容 |
|---|---|
| `source.txt` | 运行过程中出现的原文，每行一句、不重复，句内换行写成 `\n`。即使关闭实时翻译也会记录 |
| `<语言>.jsonl` | 译文缓存，翻译过一次以后直接读取 |
| `translated.<语言>.txt` | 与 `source.txt` **行号一一对应**的译文文件（导出/导入用） |

## 不用实时翻译的用法
设置 → 翻译 → 游戏原文与离线翻译 → 选游戏：
1. 「用当前翻译方式翻译全部原文」：用机器翻译或 AI 批量翻完，之后玩游戏直接读译文。
2. 「导出原文文件」→ 交给任意外部 AI → 把结果存成同样行数的文本 →「导入译文文件」。

## 编译
把本目录传到 GitHub，Actions → build-apk → 运行，产物 `wipi-translate-apk`。
Workflow 会自动克隆 wie 核心（rev 2290ffff）并应用 `patches/wie-text-hook.patch`。
本地编译：把 wie 克隆到本目录的同级目录 `wie/`，应用同一个补丁。
