#include "mt_core.h"

#include <algorithm>
#include <cstdio>
#include <vector>

#include "llama.h"

struct MtHandle {
    llama_model *model = nullptr;
    llama_context *ctx = nullptr;
    const llama_vocab *vocab = nullptr;
    int n_ctx = 0;
};

static void quiet_log(enum ggml_log_level level, const char *text, void *) {
    // 只保留错误，避免 logcat 被刷屏
    if (level == GGML_LOG_LEVEL_ERROR) fputs(text, stderr);
}

MtHandle *mt_load(const char *path, int n_threads, int n_ctx, bool low_mem, std::string &err) {
    static bool inited = false;
    if (!inited) {
        llama_log_set(quiet_log, nullptr);
        llama_backend_init();
        inited = true;
    }
    llama_model_params mp = llama_model_default_params();
    // 模型文件按需映射进内存，系统缺内存时可以回收，比整体读入更不容易被杀
    mp.load_mode = LLAMA_LOAD_MODE_MMAP;
    // 权重重排（ARM 上能提速）要把权重另存一份到内存，内存紧张的档位关掉
    mp.use_extra_bufts = !low_mem;
    mp.n_gpu_layers = 0;
    llama_model *model = llama_model_load_from_file(path, mp);
    if (!model) {
        err = "load model failed (file missing/corrupt, or llama.cpp too old for this model)";
        return nullptr;
    }
    llama_context_params cp = llama_context_default_params();
    cp.n_ctx = (uint32_t)n_ctx;
    cp.n_batch = 256;
    cp.n_ubatch = 256;
    cp.n_threads = n_threads;
    cp.n_threads_batch = n_threads;
    llama_context *ctx = llama_init_from_model(model, cp);
    if (!ctx) {
        llama_model_free(model);
        err = "create context failed (out of memory?)";
        return nullptr;
    }
    auto *h = new MtHandle();
    h->model = model;
    h->ctx = ctx;
    h->vocab = llama_model_get_vocab(model);
    h->n_ctx = n_ctx;
    return h;
}

void mt_free(MtHandle *h) {
    if (!h) return;
    if (h->ctx) llama_free(h->ctx);
    if (h->model) llama_model_free(h->model);
    delete h;
}

static std::string apply_chat(MtHandle *h, const std::string &user) {
    const char *tmpl = llama_model_chat_template(h->model, nullptr);
    llama_chat_message msg{"user", user.c_str()};
    std::vector<char> buf(user.size() * 2 + 512);
    int n = llama_chat_apply_template(tmpl, &msg, 1, true, buf.data(), (int)buf.size());
    if (n > (int)buf.size()) {
        buf.resize((size_t)n);
        n = llama_chat_apply_template(tmpl, &msg, 1, true, buf.data(), (int)buf.size());
    }
    if (n < 0) return user;  // 模板不认识时退回原始提示词
    return std::string(buf.data(), (size_t)n);
}

bool mt_generate(MtHandle *h, const std::string &user_prompt, int max_new, std::string &out, std::string &err,
                 const volatile bool *cancel) {
    out.clear();
    if (!h) {
        err = "model not loaded";
        return false;
    }
    std::string prompt = apply_chat(h, user_prompt);

    int need = -llama_tokenize(h->vocab, prompt.c_str(), (int)prompt.size(), nullptr, 0, true, true);
    if (need <= 0) {
        err = "tokenize failed";
        return false;
    }
    std::vector<llama_token> toks((size_t)need);
    if (llama_tokenize(h->vocab, prompt.c_str(), (int)prompt.size(), toks.data(), (int)toks.size(), true, true) < 0) {
        err = "tokenize failed";
        return false;
    }
    if ((int)toks.size() + 8 >= h->n_ctx) {
        err = "prompt too long";
        return false;
    }
    max_new = std::min(max_new, h->n_ctx - (int)toks.size() - 1);

    llama_memory_clear(llama_get_memory(h->ctx), true);

    // 官方推荐参数：temperature 0.7, top_p 0.6, top_k 20, repetition_penalty 1.05
    llama_sampler *smpl = llama_sampler_chain_init(llama_sampler_chain_default_params());
    llama_sampler_chain_add(smpl, llama_sampler_init_penalties(llama_vocab_n_tokens(h->vocab), 64, 1.05f, 0.0f, 0.0f));
    llama_sampler_chain_add(smpl, llama_sampler_init_top_k(20));
    llama_sampler_chain_add(smpl, llama_sampler_init_top_p(0.6f, 1));
    llama_sampler_chain_add(smpl, llama_sampler_init_temp(0.7f));
    llama_sampler_chain_add(smpl, llama_sampler_init_dist(1234));

    bool ok = true;
    llama_batch batch = llama_batch_get_one(toks.data(), (int)toks.size());
    for (int i = 0; i < max_new; i++) {
        if (cancel && *cancel) {
            err = "cancelled";
            ok = false;
            break;
        }
        if (llama_decode(h->ctx, batch) != 0) {
            err = "decode failed";
            ok = false;
            break;
        }
        llama_token t = llama_sampler_sample(smpl, h->ctx, -1);
        if (llama_vocab_is_eog(h->vocab, t)) break;
        char piece[256];
        int n = llama_token_to_piece(h->vocab, t, piece, sizeof(piece), 0, false);
        if (n > 0) out.append(piece, (size_t)n);
        batch = llama_batch_get_one(&t, 1);
    }
    llama_sampler_free(smpl);
    return ok;
}
