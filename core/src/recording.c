/* The Recording buffer: one Microphone's audio for every app that records it (ADR 0032). */
#include "pattie_core.h"
#include "samples.h"

void pattie_recording_start(pattie_recording *recording, float *frames)
{
    recording->frames = frames;
    recording->start = 0;
    recording->end = 0;
    recording->running = false;
}

/* Takes the next `count` frames from the Ring, at most a buffer's worth. */
static void recording_take(pattie_recording *recording, pattie_ring *ring, uint32_t count)
{
    size_t first;
    uint32_t head =
        frame_runs(recording->end, count, PATTIE_RECORDING_FRAMES, ring->channels, &first);

    pattie_ring_read(ring, recording->frames + first, head);
    if (count > head) {
        pattie_ring_read(ring, recording->frames, count - head);
    }
    recording->end += count;
}

/* How far `a` lies past `b`, 0 if it doesn't: by distance, so time may cross zero. */
static uint64_t time_past(uint64_t a, uint64_t b)
{
    uint64_t distance = a - b;

    return distance < 0x8000000000000000u ? distance : 0;
}

/*
 * Whether a read of `count` frames at `sample_time` must start the recording over, live: the
 * first one, or one after a pause so long that the Ring no longer holds all the audio since,
 * or the buffer has no room for it.
 */
static bool recording_must_start(const pattie_recording *recording, const pattie_ring *ring,
                                 uint64_t sample_time, uint32_t count)
{
    uint64_t missed = time_past(sample_time, recording->end);
    uint32_t most = ring->capacity_frames < PATTIE_RECORDING_FRAMES ? ring->capacity_frames
                                                                    : PATTIE_RECORDING_FRAMES;

    return !recording->running || (missed > 0 && missed + count > most);
}

/* The sample time of the oldest frame still in the buffer. */
static uint64_t recording_oldest(const pattie_recording *recording)
{
    bool all_kept = recording->end - recording->start <= PATTIE_RECORDING_FRAMES;

    return all_kept ? recording->start : recording->end - PATTIE_RECORDING_FRAMES;
}

/* Copies out `count` frames the buffer has reached; those it doesn't hold are silence. */
static void recording_copy(const pattie_recording *recording, uint32_t channels,
                           uint64_t sample_time, sample_bits *out, uint32_t count)
{
    const sample_bits *kept = (const sample_bits *)recording->frames;
    uint64_t too_old = time_past(recording_oldest(recording), sample_time);
    uint32_t silent = too_old < count ? (uint32_t)too_old : count;
    uint32_t heard = count - silent;
    size_t first;
    size_t head =
        frame_runs(sample_time + silent, heard, PATTIE_RECORDING_FRAMES, channels, &first) *
        (size_t)channels;

    for (size_t i = 0; i < (size_t)silent * channels; i++) {
        out[i] = 0;
    }
    out += (size_t)silent * channels;
    copy_run(out, kept + first, head);
    copy_run(out + head, kept, (size_t)heard * channels - head);
}

void pattie_recording_read(pattie_recording *recording, pattie_ring *ring, uint64_t sample_time,
                           float *dst, uint32_t count)
{
    uint32_t channels = pattie_ring_channels(ring);
    sample_bits *out = (sample_bits *)dst;

    if (count > 0 && recording_must_start(recording, ring, sample_time, count)) {
        (void)pattie_ring_skip_stale(ring, count);
        recording->start = sample_time;
        recording->end = sample_time;
        recording->running = true;
    }
    /* In parts the buffer can hold. */
    while (count > 0) {
        uint32_t part = count < PATTIE_RECORDING_FRAMES ? count : PATTIE_RECORDING_FRAMES;

        recording_take(recording, ring, (uint32_t)time_past(sample_time + part, recording->end));
        recording_copy(recording, channels, sample_time, out, part);
        out += (size_t)part * channels;
        sample_time += part;
        count -= part;
    }
}
