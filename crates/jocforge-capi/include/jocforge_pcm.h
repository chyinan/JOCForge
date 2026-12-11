#ifndef JOCFORGE_PCM_H
#define JOCFORGE_PCM_H

#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

typedef struct JocforgePcmEncoder JocforgePcmEncoder;
enum {
    JOCFORGE_PCM_OK = 0,
    JOCFORGE_PCM_NEED_INPUT = 1,
    JOCFORGE_PCM_FINISHED = 2,
    JOCFORGE_PCM_BACKPRESSURE = 3,
    JOCFORGE_PCM_ERROR = -1,
    JOCFORGE_PCM_PANIC = -2
};

/* Strings are NUL-terminated UTF-8, borrowed for open only. channel_order is
   NULL for the layout's default order, or a comma-separated list of roles.
   joc_layout is the output index (0..4), codec_rate_kbps the carrier rate.
   Supply a supported layout/profile, 48000 Hz, dialnorm -31..-1 and both DRC
   strings, e.g. "none". Unsupported combinations return ERROR. */
typedef struct {
    const char *channel_layout, *channel_order, *line_drc, *rf_drc;
    uint32_t sample_rate, codec_rate_kbps;
    uint8_t joc_layout;
    int8_t dialnorm;
} JocforgePcmConfig;

/* Any call accepting an error pointer can receive NULL. Messages are NUL-terminated. */
typedef struct { char message[256]; } JocforgePcmError;

/* Data is owned by the encoder until the next pull, reset, seek, cancel or destroy.
   pts_samples is the epoch-relative programme position plus the chosen seek origin.
   Valid audio starts skip_samples into the decoded AU and lasts valid_samples. */
typedef struct {
    const uint8_t *data;
    size_t size;
    uint64_t pts_samples, epoch;
    uint32_t valid_samples, skip_samples;
} JocforgePcmAu;

/* Counts refer to the current epoch. has_* flags distinguish a measured zero
   from an observation that has not happened yet. */
typedef struct {
    uint32_t codec_delay_samples, callback_lookahead_samples;
    uint32_t first_live_au_input_frames, steady_programme_lookahead_samples;
    uint64_t first_au_produced_at_frames, first_au_pulled_at_frames, last_live_lookahead_frames;
    uint64_t accepted_frames, delivered_aus;
    uint8_t has_produced, has_pulled, has_live_lookahead, first_au_produced_after_finish;
} JocforgePcmLatency;

/* Supply a writable handle slot. Destroy each successful handle exactly once.
   Calls on one handle must be serialized. Separate handles are independent.
   The caller owns all input and struct buffers. Each pointer must be suitably
   aligned and live for its stated extent. Distinct output buffers must not alias.
   A PANIC retires the handle. Destroy it to release its resources. */
int32_t jocforge_pcm_open(const JocforgePcmConfig *, JocforgePcmEncoder **, JocforgePcmError *);
void jocforge_pcm_destroy(JocforgePcmEncoder *);
/* Counts are sample frames. A BACKPRESSURE result can consume a prefix. Pull
   pending AUs, then resubmit the suffix beginning at *consumed. */
int32_t jocforge_pcm_push_interleaved(JocforgePcmEncoder *, const float *, size_t frames, size_t *consumed, JocforgePcmError *);
int32_t jocforge_pcm_push_planar(JocforgePcmEncoder *, const float *const *planes, size_t channels, size_t frames, size_t *consumed, JocforgePcmError *);
int32_t jocforge_pcm_pull(JocforgePcmEncoder *, JocforgePcmAu *, JocforgePcmError *);
int32_t jocforge_pcm_finish(JocforgePcmEncoder *, JocforgePcmError *);
int32_t jocforge_pcm_cancel(JocforgePcmEncoder *, JocforgePcmError *);
int32_t jocforge_pcm_reset(JocforgePcmEncoder *, JocforgePcmError *);
int32_t jocforge_pcm_seek(JocforgePcmEncoder *, uint64_t origin_samples, JocforgePcmError *);
int32_t jocforge_pcm_latency(JocforgePcmEncoder *, JocforgePcmLatency *, JocforgePcmError *);

#ifdef __cplusplus
}
#endif
#endif
