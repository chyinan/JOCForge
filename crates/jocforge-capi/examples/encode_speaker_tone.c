/* Creates a 7.1.4 mix with a front-left square wave and writes complete AUs. */
#include "jocforge_pcm.h"
#include <stdio.h>

static int drain(JocforgePcmEncoder *encoder, FILE *file, JocforgePcmError *error) {
    JocforgePcmAu au;
    int status;
    while ((status = jocforge_pcm_pull(encoder, &au, error)) == JOCFORGE_PCM_OK) {
        if (fwrite(au.data, 1, au.size, file) != au.size) {
            perror("writing EC-3");
            return JOCFORGE_PCM_ERROR;
        }
    }
    return status;
}

int main(int argc, char **argv) {
    if (argc != 2) {
        fprintf(stderr, "usage: encode_speaker_tone NEW_OUTPUT.ec3\n");
        return 2;
    }
    JocforgePcmConfig config = {"7.1.4", NULL, "none", "none", 48000, 1024, 3, -24};
    JocforgePcmError error = {{0}};
    JocforgePcmEncoder *encoder = NULL;
    if (jocforge_pcm_open(&config, &encoder, &error) != JOCFORGE_PCM_OK) {
        fprintf(stderr, "%s\n", error.message);
        return 1;
    }
    FILE *file = fopen(argv[1], "wbx");
    if (file == NULL) {
        perror("creating output");
        jocforge_pcm_destroy(encoder);
        return 1;
    }
    size_t position = 0;
    int success = 0;
    while (position < 8193) {
        float pcm[256 * 12] = {0};
        size_t frames = 8193 - position < 256 ? 8193 - position : 256;
        for (size_t i = 0; i < frames; ++i) {
            pcm[i * 12] = (position + i) % 100 < 50 ? 0.125f : -0.125f;
        }
        size_t consumed = 0;
        int status = jocforge_pcm_push_interleaved(encoder, pcm, frames, &consumed, &error);
        if (status != JOCFORGE_PCM_OK && status != JOCFORGE_PCM_BACKPRESSURE) goto done;
        position += consumed;
        if (drain(encoder, file, &error) != JOCFORGE_PCM_NEED_INPUT) goto done;
    }
    if (jocforge_pcm_finish(encoder, &error) != JOCFORGE_PCM_OK) goto done;
    success = drain(encoder, file, &error) == JOCFORGE_PCM_FINISHED;
done:
    if (!success && error.message[0]) fprintf(stderr, "%s\n", error.message);
    jocforge_pcm_destroy(encoder);
    if (fclose(file) != 0) success = 0;
    if (!success) remove(argv[1]);
    return success ? 0 : 1;
}
