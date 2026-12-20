#pragma once
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

struct AVFrame;
void* studio_preview_export_open(const char* token);
void studio_preview_export_frame(void* channel, const struct AVFrame* frame, int64_t now);
void studio_preview_export_close(void* channel);

#ifdef __cplusplus
}
#endif
