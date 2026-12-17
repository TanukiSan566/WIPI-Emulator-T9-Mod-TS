// 本机离线翻译核心：用 llama.cpp 跑 Hy-MT 系列 GGUF（hunyuan-dense 架构）。不依赖 JNI，方便单独编译检查。
#pragma once
#include <string>

struct MtHandle;

// 加载模型。n_ctx 是上下文长度（游戏句子很短，1024 足够），n_threads 是推理线程数，low_mem 为真时少占内存（牺牲一点速度）。失败返回 nullptr 并写入 err。
MtHandle *mt_load(const char *path, int n_threads, int n_ctx, bool low_mem, std::string &err);

// 翻译一条：user_prompt 是完整的用户提示词（已含目标语言和原文）。成功返回 true，译文写入 out。
// cancel 不为空且被置 true 时尽快中止。
bool mt_generate(MtHandle *h, const std::string &user_prompt, int max_new, std::string &out, std::string &err,
                 const volatile bool *cancel);

void mt_free(MtHandle *h);
