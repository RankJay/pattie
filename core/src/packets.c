/* Packet decisions for a system side that streams in packets: when a Pass fires, what it moves. */
#include "pattie_core.h"

/* How often a waiting pass looks again (pattie_packet_hold): 0.5 ms. */
#define HOLD_POLL_100NS 5000u

/* Whether packet `a` comes after `b`: by distance, so it holds where the numbers start over. */
static bool packet_after(uint32_t a, uint32_t b)
{
    uint32_t distance = a - b;

    return distance != 0 && distance < 0x80000000u;
}

static uint64_t half_packet_ticks(const pattie_packet_shape *shape)
{
    return pattie_clock_ticks_for(shape->frames / 2u, shape->tick_hz, shape->sample_rate);
}

pattie_packet_pass pattie_packet_schedule(const pattie_packet_shape *shape, uint64_t *start_ticks,
                                          uint64_t packets_done, uint64_t completed_ticks,
                                          uint64_t now_ticks)
{
    pattie_packet_pass pass = {0};
    uint64_t fire_at;

    /* A stream may run as far behind as the engine's buffer holds, and catch up. */
    pass.stalled =
        pattie_clock_next_pass(start_ticks, packets_done, shape->frames, shape->count, now_ticks,
                               shape->tick_hz, shape->sample_rate, &pass.due_ticks);
    pass.late = pass.due_ticks <= now_ticks;
    fire_at = pass.due_ticks;
    /*
     * Windows reads only the newest packet: a second one completed before it has woken up to
     * read the first replaces it, and the recording loses 10 ms. At two passes a packet the
     * stream still catches up.
     */
    if (shape->kind == PATTIE_KIND_MICROPHONE && shape->count >= 2 && completed_ticks != 0) {
        uint64_t soonest = completed_ticks + half_packet_ticks(shape);

        if (pass.due_ticks < soonest) {
            pass.spaced = true;
            fire_at = soonest;
        }
    }
    if (fire_at > now_ticks) {
        /* 100 ns units: the ticks converted at 10 MHz. */
        pass.wait_100ns = pattie_clock_frames(now_ticks, fire_at, shape->tick_hz, 10000000u);
    }
    return pass;
}

uint64_t pattie_packet_resume(const pattie_packet_shape *shape, uint64_t paused_frames,
                              uint64_t now_ticks)
{
    /* As in Microsoft's ACX stream engine. A whole packet more would put the position ahead
     * of the packets, further with each pause. */
    return now_ticks - pattie_clock_ticks_for(paused_frames, shape->tick_hz, shape->sample_rate);
}

uint64_t pattie_packet_position(const pattie_packet_shape *shape, bool running,
                                uint64_t start_ticks, uint64_t paused_frames, uint64_t now_ticks)
{
    return running ? pattie_clock_frames(start_ticks, now_ticks, shape->tick_hz, shape->sample_rate)
                   : paused_frames;
}

uint32_t pattie_packet_captured(uint32_t current)
{
    return current - 1u;
}

uint64_t pattie_packet_stamp_ns(const pattie_packet_shape *shape, uint32_t ahead,
                                uint64_t now_ticks)
{
    return pattie_clock_ns(now_ticks, shape->tick_hz) +
           (uint64_t)ahead * shape->frames * 1000000000u / shape->sample_rate;
}

pattie_packet_report pattie_packet_reported(uint32_t current, uint32_t packet)
{
    if (packet_after(current, packet)) {
        return PATTIE_PACKET_ENDED;
    }
    if (packet_after(packet, current + 1u)) {
        return PATTIE_PACKET_TOO_EARLY;
    }
    return packet == current ? PATTIE_PACKET_PLAYING : PATTIE_PACKET_NEXT;
}

bool pattie_packet_missing(const pattie_packet_shape *shape, uint32_t packet, bool reports,
                           uint32_t written)
{
    return shape->count >= 2 && reports && written != packet;
}

uint32_t pattie_packet_drain_count(const pattie_packet_shape *shape, uint32_t next_drain,
                                   uint32_t current, uint32_t written, bool *early)
{
    uint32_t last;

    /* The engine writes a packet's buffer only before reporting it and after it completes: a
     * reported packet is whole, and stays so until then. */
    *early = shape->count >= 2 && written == current + 1u;
    last = *early ? current + 1u : current;
    return packet_after(next_drain, last) ? 0u : last - next_drain + 1u;
}

uint64_t pattie_packet_hold(const pattie_packet_shape *shape, bool next_missing,
                            uint64_t fired_ticks, uint64_t *held_since)
{
    /*
     * Once the pass completes its packet, the engine can no longer write the one after. It
     * normally has, long before; but a pass soon after a late one leaves it no time, and it
     * would skip that packet: 10 ms of its audio lost. The app misses nothing meanwhile: it
     * already has the current packet, drained early.
     */
    bool waited_enough = *held_since != 0 && fired_ticks - *held_since >= half_packet_ticks(shape);

    if (!next_missing || waited_enough) {
        *held_since = 0;
        return 0;
    }
    if (*held_since == 0) {
        *held_since = fired_ticks;
    }
    return HOLD_POLL_100NS;
}
