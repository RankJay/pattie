/*
 * Moving samples between a caller's buffer and a circular one (the Ring, the Recording buffer).
 *
 * Samples are only ever copied, never computed on, so they move as raw 32-bit
 * patterns. That keeps every floating-point instruction out of the driver: no
 * FPU state to worry about at raised IRQL, and no _fltused on x64. Silence is
 * all-zero bits, which is exactly 0.0f.
 */
#ifndef CORE_SAMPLES_H
#define CORE_SAMPLES_H

#include <stddef.h>
#include <stdint.h>

_Static_assert(sizeof(float) == sizeof(uint32_t), "samples are 32-bit");
typedef uint32_t sample_bits;

/*
 * `count` frames from counter `position` lie in at most two runs: from sample
 * `*first` to the end of the frames area, then on from its start. Returns the
 * first run's frames. A mask, as the capacity is a power of two: a division per
 * frame was most of a Pass's cost.
 */
static inline uint32_t frame_runs(uint64_t position, uint32_t count, uint32_t capacity_frames,
                                  uint32_t channels, size_t *first)
{
    uint32_t slot = (uint32_t)(position & (uint64_t)(capacity_frames - 1u));
    uint32_t to_end = capacity_frames - slot;

    *first = (size_t)slot * channels;
    return count < to_end ? count : to_end;
}

/*
 * Copies one run. Each copy moves whole frames: `count` frames are
 * `count * channels` samples, interleaved, in both buffers alike. A plain loop
 * over contiguous samples: the two buffers never overlap (restrict) and the
 * length is fixed on entry, so compilers make it a block copy.
 */
static inline void copy_run(sample_bits *restrict to, const sample_bits *restrict from,
                            size_t samples)
{
    for (size_t i = 0; i < samples; i++) {
        to[i] = from[i];
    }
}

#endif /* CORE_SAMPLES_H */
