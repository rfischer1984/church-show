// Church Show's Listen engine: a small C layer over whisper.cpp, built into one library
// (cs_listen.dll on Windows, libcs_listen.dylib on a Mac) that Church Show loads at run time.
// Three calls, plain C types only, so the Rust side never depends on whisper.cpp's structs.
#include "whisper.h"
#include <string.h>

#if defined(_WIN32)
#define CS_API __declspec(dllexport)
#else
#define CS_API __attribute__((visibility("default")))
#endif

// The engine's version, so Church Show can refuse a library it doesn't know.
CS_API int cs_listen_version(void) { return 1; }

// Loads a model file (ggml .bin). gpu: 1 = use the graphics card where whisper.cpp can (Metal on a Mac).
// NULL when the file can't be read.
CS_API void *cs_listen_open(const char *model_path, int gpu) {
    struct whisper_context_params cp = whisper_context_default_params();
    cp.use_gpu = gpu != 0;
    return whisper_init_from_file_with_params(model_path, cp);
}

// Turns `n` samples (16 kHz mono, -1..1) into English words, written to `out` (UTF-8, always ended with 0).
// `hints`: words likely to be heard (may be NULL). Text whisper scores as "nobody speaking" above `max_no_speech`
// is left out. Returns the length written, or a negative number when whisper.cpp failed.
CS_API int cs_listen_hear(void *ctx, const float *samples, int n, const char *hints, int threads,
                          float max_no_speech, char *out, int out_len) {
    if (!ctx || !out || out_len < 1) return -1;
    out[0] = 0;
    struct whisper_full_params p = whisper_full_default_params(WHISPER_SAMPLING_GREEDY);
    p.language = "en";
    p.n_threads = threads > 0 ? threads : 4;
    p.no_context = true;
    p.single_segment = true;
    p.suppress_blank = true;
    p.print_progress = false;
    p.print_realtime = false;
    p.print_timestamps = false;
    p.print_special = false;
    if (hints && hints[0]) p.initial_prompt = hints;
    if (whisper_full((struct whisper_context *)ctx, p, samples, n) != 0) return -2;
    int len = 0;
    int segs = whisper_full_n_segments((struct whisper_context *)ctx);
    for (int i = 0; i < segs; i++) {
        if (whisper_full_get_segment_no_speech_prob((struct whisper_context *)ctx, i) > max_no_speech) continue;
        const char *t = whisper_full_get_segment_text((struct whisper_context *)ctx, i);
        int tl = (int)strlen(t);
        if (len + tl >= out_len) tl = out_len - 1 - len;
        if (tl <= 0) break;
        memcpy(out + len, t, (size_t)tl);
        len += tl;
    }
    out[len] = 0;
    return len;
}

CS_API void cs_listen_close(void *ctx) {
    if (ctx) whisper_free((struct whisper_context *)ctx);
}

// whisper.cpp's own log lines go nowhere (Church Show writes its own).
static void quiet(enum ggml_log_level level, const char *text, void *data) { (void)level; (void)text; (void)data; }
CS_API void cs_listen_quiet(void) { whisper_log_set(quiet, NULL); }
