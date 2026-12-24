/*
 * Streaming: Windows' audio engine and the Ring, one copy per packet (ADR 0010).
 *
 * The engine picks the packet count and size. A high-resolution timer fires once
 * per packet: it fills the current capture packet from the Ring, or drains render
 * packets into it, then tells ACX the packet is complete. The core decides when each
 * pass fires, which packets it drains and whether it waits for one (pattie_packet_*),
 * and gives the reported position (pattie_clock_*). Here are only the reads those
 * decisions need, the timer, the copies and the counters for the trace.
 */
#include "shell.h"

#define MAX_PACKETS 2

typedef struct _STREAM_CONTEXT {
    ACXSTREAM Stream;
    CIRCUIT_DEVICE_CONTEXT *Device;
    WDFTIMER Timer;
    PVOID Packets[MAX_PACKETS];
    pattie_packet_shape Shape; /* count and frames are 0 until the packets are allocated */
    ULONG PacketSize;          /* bytes */
    ULONG BytesPerFrame;       /* from the stream's format */
    BOOLEAN Pcm16; /* 16-bit PCM, converted in the copy; else float, copied (ADR 0005) */
    ULONG FirstPacketOffset;
    volatile BOOLEAN Running; /* cleared before the timer stops: passes only re-arm while set */
    /* QPC of position 0, as if the stream had never paused: moved past pauses and stalls. */
    volatile ULONGLONG StartTicks;
    volatile ULONGLONG PausedFrames; /* position while not running */
    ULONGLONG PacketsDone; /* since position 0 */
    volatile LONG CurrentPacket;
    /*
     * Render only. The packet each buffer holds, by the engine's reports
     * (SetRenderPacket), and whether it has reported any: a stream that never does
     * is drained as it is. And the next packet to drain into the Ring: each is
     * drained once, in order. All start over with CurrentPacket (ReleaseHardware),
     * at packet 0, which the engine writes before the stream runs.
     */
    volatile LONG WrittenPacket[MAX_PACKETS];
    volatile LONG Reports;
    ULONG NextDrain;
    volatile LONG64 LastPacketStart;
    volatile LONG64 CurrentPacketStart;
    /*
     * Timing since the stream last started running, reported in the StreamStopped
     * event (trace.h). Written by the timer pass and Run only; read after the timer
     * is stopped and waited for.
     */
    ULONGLONG DueTicks; /* when the armed pass should fire */
    ULONGLONG HeldSince; /* render: when the waiting pass first fired; 0 if none waits */
    ULONGLONG Passes;
    ULONGLONG LatePasses; /* armed when already due: the timer fell behind */
    ULONGLONG Stalls; /* so far behind the schedule skipped ahead (pattie_clock_next_pass) */
    ULONGLONG MaxLatenessTicks; /* worst pass: fired this long after it was due */
    ULONGLONG TotalLatenessTicks;
    ULONGLONG EarlyPasses; /* render: drained the next packet a packet early */
    ULONGLONG OnTimePasses; /* render: the next one wasn't reported written yet */
    ULONGLONG SpacedPasses; /* capture: kept apart from the one before */
    ULONGLONG HeldPasses; /* render: waited for the next one to be written */
    ULONGLONG MissingPackets; /* render: never written by the engine, sent as silence */
} STREAM_CONTEXT;
WDF_DECLARE_CONTEXT_TYPE_WITH_NAME(STREAM_CONTEXT, StreamContext)

typedef struct _TIMER_CONTEXT {
    STREAM_CONTEXT *StreamCtx;
} TIMER_CONTEXT;
WDF_DECLARE_CONTEXT_TYPE_WITH_NAME(TIMER_CONTEXT, TimerContext)

static EVT_ACX_STREAM_PREPARE_HARDWARE EvtStreamPrepareHardware;
static EVT_ACX_STREAM_RELEASE_HARDWARE EvtStreamReleaseHardware;
static EVT_ACX_STREAM_RUN EvtStreamRun;
static EVT_ACX_STREAM_PAUSE EvtStreamPause;
static EVT_ACX_STREAM_GET_HW_LATENCY EvtStreamGetHwLatency;
static EVT_ACX_STREAM_ALLOCATE_RTPACKETS EvtStreamAllocateRtPackets;
static EVT_ACX_STREAM_FREE_RTPACKETS EvtStreamFreeRtPackets;
static EVT_ACX_STREAM_GET_CAPTURE_PACKET EvtStreamGetCapturePacket;
static EVT_ACX_STREAM_SET_RENDER_PACKET EvtStreamSetRenderPacket;
static EVT_ACX_STREAM_GET_CURRENT_PACKET EvtStreamGetCurrentPacket;
static EVT_ACX_STREAM_GET_PRESENTATION_POSITION EvtStreamGetPresentationPosition;
static EVT_WDF_TIMER EvtStreamTimer;

static ULONGLONG Now(void)
{
    return (ULONGLONG)KeQueryPerformanceCounter(NULL).QuadPart;
}

/* Ticks as microseconds, with the core clock's overflow-safe conversion. */
static ULONGLONG TicksToUs(const STREAM_CONTEXT *StreamCtx, ULONGLONG Ticks)
{
    return pattie_clock_frames(0, Ticks, StreamCtx->Shape.tick_hz, 1000000u);
}

/*
 * The StreamStopped event: how the timer kept up since the stream last ran, plus
 * the Ring's Gap and Overflow totals. Called with the timer stopped.
 */
static VOID TraceStreamStopped(const STREAM_CONTEXT *StreamCtx, const char *Reason)
{
    CIRCUIT_DEVICE_CONTEXT *device = StreamCtx->Device;
    uint64_t gapFrames = 0;
    uint64_t overflowFrames = 0;
    ULONGLONG averageLatenessTicks =
        StreamCtx->Passes == 0 ? 0 : StreamCtx->TotalLatenessTicks / StreamCtx->Passes;

    if (ExAcquireRundownProtection(&device->Rundown)) {
        pattie_ring_losses(device->Ring, &gapFrames, &overflowFrames);
        ExReleaseRundownProtection(&device->Rundown);
    }
    TraceLoggingWrite(
        TraceProvider, "StreamStopped", TraceLoggingLevel(TRACE_LEVEL_INFO),
        TraceLoggingUInt32(device->DeviceId, "DeviceId"), TraceLoggingString(Reason, "Reason"),
        TraceLoggingUInt64(StreamCtx->Passes, "Passes"),
        TraceLoggingUInt64(StreamCtx->LatePasses, "LatePasses"),
        TraceLoggingUInt64(StreamCtx->Stalls, "Stalls"),
        TraceLoggingUInt64(TicksToUs(StreamCtx, StreamCtx->MaxLatenessTicks), "MaxLatenessUs"),
        TraceLoggingUInt64(TicksToUs(StreamCtx, averageLatenessTicks), "AvgLatenessUs"),
        TraceLoggingUInt64(gapFrames, "RingGapFrames"),
        TraceLoggingUInt64(overflowFrames, "RingOverflowFrames"),
        TraceLoggingUInt64(StreamCtx->EarlyPasses, "EarlyRenderPasses"),
        TraceLoggingUInt64(StreamCtx->OnTimePasses, "OnTimeRenderPasses"),
        TraceLoggingUInt64(StreamCtx->SpacedPasses, "SpacedCapturePasses"),
        TraceLoggingUInt64(StreamCtx->HeldPasses, "HeldRenderPasses"),
        TraceLoggingUInt64(StreamCtx->MissingPackets, "MissingRenderPackets"));
}

/*
 * The position, and the time `At` it holds for: one clock reading for both. The
 * start is read before the clock, because a pass may move it past a stall at any
 * moment, and a start later than `At` would make the position enormous.
 */
static ULONGLONG Position(const STREAM_CONTEXT *StreamCtx, ULONGLONG *At)
{
    BOOLEAN running = StreamCtx->Running;
    ULONGLONG start = StreamCtx->StartTicks;

    *At = Now();
    return pattie_packet_position(&StreamCtx->Shape, running, start, StreamCtx->PausedFrames, *At);
}

/* Arms the timer for the next pass (pattie_packet_schedule). `CompletedAt`: when the last pass
 * completed its packet, 0 if none has since Run. */
static VOID ScheduleNextPass(STREAM_CONTEXT *StreamCtx, ULONGLONG CompletedAt)
{
    uint64_t start = StreamCtx->StartTicks;
    pattie_packet_pass pass = pattie_packet_schedule(&StreamCtx->Shape, &start,
                                                     StreamCtx->PacketsDone, CompletedAt, Now());

    if (pass.stalled) {
        StreamCtx->StartTicks = start;
        StreamCtx->Stalls++;
    }
    StreamCtx->DueTicks = pass.due_ticks;
    if (pass.late) {
        StreamCtx->LatePasses++;
    }
    if (pass.spaced) {
        StreamCtx->SpacedPasses++;
    }
    /* Negative: from now. -1: as soon as possible. */
    (void)WdfTimerStart(StreamCtx->Timer, pass.wait_100ns == 0 ? -1 : -(LONGLONG)pass.wait_100ns);
}

/* The packet last reported written into render packet `Packet`'s buffer. */
static ULONG WrittenInto(STREAM_CONTEXT *StreamCtx, ULONG Packet)
{
    return (ULONG)InterlockedCompareExchange(&StreamCtx->WrittenPacket[Packet % MAX_PACKETS], 0, 0);
}

/* Whether the engine skipped render packet `Packet` (pattie_packet_missing). */
static BOOLEAN PacketMissing(STREAM_CONTEXT *StreamCtx, ULONG Packet)
{
    /* In this order: SetRenderPacket stores the packet first, then that there are reports. */
    bool reports = InterlockedCompareExchange(&StreamCtx->Reports, 0, 0) != 0;
    ULONG written = WrittenInto(StreamCtx, Packet);

    return pattie_packet_missing(&StreamCtx->Shape, Packet, reports, written);
}

/*
 * Copies render packet `Packet` (its number, not its index) into the Ring, or as
 * much silence if the engine skipped it: the app must not hear old audio again.
 */
static VOID DrainRenderPacket(STREAM_CONTEXT *StreamCtx, ULONG Packet)
{
    ULONG index = Packet % StreamCtx->Shape.count;
    uint32_t frames = StreamCtx->Shape.frames;
    const UCHAR *packet =
        (const UCHAR *)StreamCtx->Packets[index] + (index == 0 ? StreamCtx->FirstPacketOffset : 0);

    if (PacketMissing(StreamCtx, Packet)) {
        StreamCtx->MissingPackets++;
        pattie_ring_write_silence(StreamCtx->Device->Ring, frames);
    } else if (StreamCtx->Pcm16) {
        pattie_ring_write_pcm16(StreamCtx->Device->Ring, (const int16_t *)packet, frames);
    } else {
        pattie_ring_write(StreamCtx->Device->Ring, (const float *)packet, frames);
    }
}

/*
 * A Speaker's pass at packet `Current`: drains what is due (pattie_packet_drain_count).
 * Returns how many packets past the current one the Ring now holds (0 or 1).
 */
static ULONG DrainRender(STREAM_CONTEXT *StreamCtx, ULONG Current)
{
    bool early;
    uint32_t count = pattie_packet_drain_count(&StreamCtx->Shape, StreamCtx->NextDrain, Current,
                                               WrittenInto(StreamCtx, Current + 1), &early);

    if (early) {
        StreamCtx->EarlyPasses++;
    } else {
        StreamCtx->OnTimePasses++;
    }
    for (; count > 0; count--) {
        DrainRenderPacket(StreamCtx, StreamCtx->NextDrain++);
    }
    return early ? 1 : 0;
}

/*
 * Whether a Speaker's pass at packet `Current` waits for the engine to write the one after
 * it (pattie_packet_hold), having armed the timer to look again.
 */
static BOOLEAN HoldPass(STREAM_CONTEXT *StreamCtx, ULONG Current, ULONGLONG FiredAt)
{
    BOOLEAN waiting = StreamCtx->HeldSince != 0;
    BOOLEAN missing = StreamCtx->Running && PacketMissing(StreamCtx, Current + 1);
    uint64_t wait = pattie_packet_hold(&StreamCtx->Shape, missing, FiredAt, &StreamCtx->HeldSince);

    if (wait == 0) {
        return FALSE;
    }
    if (!waiting) {
        StreamCtx->HeldPasses++;
    }
    (void)WdfTimerStart(StreamCtx->Timer, -(LONGLONG)wait);
    return TRUE;
}

static VOID EvtStreamTimer(WDFTIMER Timer)
{
    STREAM_CONTEXT *streamCtx = TimerContext(Timer)->StreamCtx;
    CIRCUIT_DEVICE_CONTEXT *device = streamCtx->Device;
    ULONG index = (ULONG)streamCtx->CurrentPacket % streamCtx->Shape.count;
    UCHAR *packet =
        (UCHAR *)streamCtx->Packets[index] + (index == 0 ? streamCtx->FirstPacketOffset : 0);
    ULONGLONG firedAt = Now();
    ULONGLONG completedAt;
    ULONG completed;
    ULONG ahead = 0;
    uint64_t stampNs;

    if (streamCtx->HeldSince == 0) { /* a waiting pass was counted when it first fired */
        if (firedAt > streamCtx->DueTicks) {
            ULONGLONG lateness = firedAt - streamCtx->DueTicks;

            streamCtx->TotalLatenessTicks += lateness;
            if (lateness > streamCtx->MaxLatenessTicks) {
                streamCtx->MaxLatenessTicks = lateness;
            }
        }
        streamCtx->Passes++;
    }
    if (device->Kind == PATTIE_KIND_SPEAKER &&
        HoldPass(streamCtx, (ULONG)streamCtx->CurrentPacket, firedAt)) {
        return;
    }

    if (ExAcquireRundownProtection(&device->Rundown)) {
        if (device->Kind == PATTIE_KIND_MICROPHONE) {
            if (streamCtx->Pcm16) {
                pattie_ring_read_pcm16(device->Ring, (int16_t *)packet, streamCtx->Shape.frames);
            } else {
                pattie_ring_read(device->Ring, (float *)packet, streamCtx->Shape.frames);
            }
        } else {
            ahead = DrainRender(streamCtx, (ULONG)streamCtx->CurrentPacket);
        }
        /* The clock pair (ADR 0022): how far this side has got, and when, in
         * nanoseconds of the performance counter, as apps read it. */
        stampNs = pattie_packet_stamp_ns(&streamCtx->Shape, ahead, Now());
        if (device->Kind == PATTIE_KIND_MICROPHONE) {
            pattie_ring_publish_read_clock(device->Ring, stampNs);
        } else {
            pattie_ring_publish_write_clock(device->Ring, stampNs);
        }
        /* Wake the app's paced writer, reader or playout (ADR 0021). */
        (void)KeSetEvent(device->WakeEvent, IO_NO_INCREMENT, FALSE);
        ExReleaseRundownProtection(&device->Rundown);
    } else if (device->Kind == PATTIE_KIND_MICROPHONE) {
        RtlZeroMemory(packet, streamCtx->PacketSize); /* Device removed: silence */
    }

    completed = (ULONG)InterlockedIncrement(&streamCtx->CurrentPacket) - 1;
    completedAt = Now();
    InterlockedExchange64(&streamCtx->LastPacketStart, streamCtx->CurrentPacketStart);
    InterlockedExchange64(&streamCtx->CurrentPacketStart, (LONG64)completedAt);
    (void)AcxRtStreamNotifyPacketComplete(streamCtx->Stream, (ULONGLONG)completed, completedAt);

    streamCtx->PacketsDone++;
    if (streamCtx->Running) {
        ScheduleNextPass(streamCtx, completedAt);
    }
}

NTSTATUS EvtCircuitCreateStream(WDFDEVICE Device, ACXCIRCUIT Circuit, ACXPIN Pin,
                                PACXSTREAM_INIT StreamInit, ACXDATAFORMAT StreamFormat,
                                const GUID *SignalProcessingMode, ACXOBJECTBAG VarArguments)
{
    ACX_STREAM_CALLBACKS streamCallbacks;
    ACX_RT_STREAM_CALLBACKS rtCallbacks;
    WDF_OBJECT_ATTRIBUTES attributes;
    STREAM_CONTEXT *streamCtx;
    LARGE_INTEGER frequency;
    ACXSTREAM stream;
    CIRCUIT_DEVICE_CONTEXT *device = CircuitDeviceContext(Device);
    ULONG bytesPerFrame = AcxDataFormatGetBlockAlign(StreamFormat);
    ULONG bitsPerSample = AcxDataFormatGetBitsPerSample(StreamFormat);
    ULONG sampleRate = AcxDataFormatGetSampleRate(StreamFormat);
    ULONG channels = AcxDataFormatGetChannelsCount(StreamFormat);
    BOOLEAN deviceShape = sampleRate == device->SampleRate && channels == device->Channels;
    BOOLEAN pcm16 =
        deviceShape && bitsPerSample == 16 && bytesPerFrame == PCM16_BYTES_PER_SAMPLE * channels;
    BOOLEAN ringFloat =
        deviceShape && bitsPerSample == 32 && bytesPerFrame == FLOAT_BYTES_PER_SAMPLE * channels;
    NTSTATUS status;

    UNREFERENCED_PARAMETER(Pin);
    UNREFERENCED_PARAMETER(SignalProcessingMode);
    UNREFERENCED_PARAMETER(VarArguments);

    /*
     * Only the host pin's two formats, at the Device's rate and channels
     * (circuit.c); refuse before anything is created.
     */
    if (!pcm16 && !ringFloat) {
        return STATUS_NOT_SUPPORTED;
    }

    ACX_STREAM_CALLBACKS_INIT(&streamCallbacks);
    streamCallbacks.EvtAcxStreamPrepareHardware = EvtStreamPrepareHardware;
    streamCallbacks.EvtAcxStreamReleaseHardware = EvtStreamReleaseHardware;
    streamCallbacks.EvtAcxStreamRun = EvtStreamRun;
    streamCallbacks.EvtAcxStreamPause = EvtStreamPause;
    status = AcxStreamInitAssignAcxStreamCallbacks(StreamInit, &streamCallbacks);
    if (!NT_SUCCESS(status)) {
        return status;
    }

    ACX_RT_STREAM_CALLBACKS_INIT(&rtCallbacks);
    rtCallbacks.EvtAcxStreamGetHwLatency = EvtStreamGetHwLatency;
    rtCallbacks.EvtAcxStreamAllocateRtPackets = EvtStreamAllocateRtPackets;
    rtCallbacks.EvtAcxStreamFreeRtPackets = EvtStreamFreeRtPackets;
    rtCallbacks.EvtAcxStreamGetCurrentPacket = EvtStreamGetCurrentPacket;
    rtCallbacks.EvtAcxStreamGetPresentationPosition = EvtStreamGetPresentationPosition;
    if (device->Kind == PATTIE_KIND_MICROPHONE) {
        rtCallbacks.EvtAcxStreamGetCapturePacket = EvtStreamGetCapturePacket;
    } else {
        rtCallbacks.EvtAcxStreamSetRenderPacket = EvtStreamSetRenderPacket;
    }
    status = AcxStreamInitAssignAcxRtStreamCallbacks(StreamInit, &rtCallbacks);
    if (!NT_SUCCESS(status)) {
        return status;
    }
    AcxStreamInitSetAcxRtStreamSupportsNotifications(StreamInit);

    WDF_OBJECT_ATTRIBUTES_INIT_CONTEXT_TYPE(&attributes, STREAM_CONTEXT);
    status = AcxRtStreamCreate(Device, Circuit, &attributes, &StreamInit, &stream);
    if (!NT_SUCCESS(status)) {
        return status;
    }

    streamCtx = StreamContext(stream);
    streamCtx->Stream = stream;
    streamCtx->Device = device;
    streamCtx->BytesPerFrame = bytesPerFrame;
    streamCtx->Pcm16 = pcm16;
    KeQueryPerformanceCounter(&frequency);
    streamCtx->Shape.kind = device->Kind;
    streamCtx->Shape.sample_rate = sampleRate; /* the Device's: the format matches it (ADR 0023) */
    streamCtx->Shape.tick_hz = (uint64_t)frequency.QuadPart;

    /* Which format Windows opened the stream in: float, or PCM16 through the conversion. */
    TraceLoggingWrite(
        TraceProvider, "StreamCreated", TraceLoggingLevel(TRACE_LEVEL_INFO),
        TraceLoggingUInt32(streamCtx->Device->DeviceId, "DeviceId"),
        TraceLoggingUInt32(streamCtx->Device->Kind, "Kind"), TraceLoggingBoolean(pcm16, "Pcm16"),
        TraceLoggingUInt32(bitsPerSample, "BitsPerSample"),
        TraceLoggingUInt32(bytesPerFrame, "BlockAlign"),
        TraceLoggingUInt32(sampleRate, "SampleRate"), TraceLoggingUInt32(channels, "Channels"));
    return STATUS_SUCCESS;
}

static NTSTATUS EvtStreamPrepareHardware(ACXSTREAM Stream)
{
    STREAM_CONTEXT *streamCtx = StreamContext(Stream);
    WDF_TIMER_CONFIG timerConfig;
    WDF_OBJECT_ATTRIBUTES attributes;
    NTSTATUS status;

    if (streamCtx->Timer != NULL) {
        return STATUS_SUCCESS;
    }
    WDF_TIMER_CONFIG_INIT(&timerConfig, EvtStreamTimer);
    timerConfig.UseHighResolutionTimer = WdfTrue;
    WDF_OBJECT_ATTRIBUTES_INIT_CONTEXT_TYPE(&attributes, TIMER_CONTEXT);
    attributes.ParentObject = Stream;
    status = WdfTimerCreate(&timerConfig, &attributes, &streamCtx->Timer);
    if (NT_SUCCESS(status)) {
        TimerContext(streamCtx->Timer)->StreamCtx = streamCtx;
    }
    return status;
}

/* Pause to Stop, as Microsoft's ACX stream engine does it: the next start begins at packet 0. */
static NTSTATUS EvtStreamReleaseHardware(ACXSTREAM Stream)
{
    STREAM_CONTEXT *streamCtx = StreamContext(Stream);
    BOOLEAN wasRunning = streamCtx->Running;

    streamCtx->Running = FALSE;
    if (streamCtx->Timer != NULL) {
        (void)WdfTimerStop(streamCtx->Timer, TRUE);
        WdfObjectDelete(streamCtx->Timer);
        streamCtx->Timer = NULL;
    }
    KeFlushQueuedDpcs();
    if (wasRunning) {
        TraceStreamStopped(streamCtx, "Release"); /* a Pause already reported otherwise */
    }

    streamCtx->PausedFrames = 0;
    streamCtx->PacketsDone = 0;
    InterlockedExchange(&streamCtx->CurrentPacket, 0);
    InterlockedExchange(&streamCtx->Reports, 0);
    for (ULONG i = 0; i < MAX_PACKETS; i++) {
        InterlockedExchange(&streamCtx->WrittenPacket[i], 0);
    }
    streamCtx->NextDrain = 0;
    InterlockedExchange64(&streamCtx->LastPacketStart, 0);
    InterlockedExchange64(&streamCtx->CurrentPacketStart, 0);
    return STATUS_SUCCESS;
}

/*
 * A Microphone starting to record: drop audio the app wrote while nobody was
 * recording, keeping one packet, so the first packet is fresh (ADR 0014). Returns
 * the frames dropped, for the StreamRun event.
 */
static ULONGLONG SkipStaleCapture(STREAM_CONTEXT *StreamCtx)
{
    CIRCUIT_DEVICE_CONTEXT *device = StreamCtx->Device;
    ULONGLONG skipped = 0;

    if (device->Kind != PATTIE_KIND_MICROPHONE || !ExAcquireRundownProtection(&device->Rundown)) {
        return 0;
    }
    skipped = pattie_ring_skip_stale(device->Ring, StreamCtx->Shape.frames);
    ExReleaseRundownProtection(&device->Rundown);
    return skipped;
}

static NTSTATUS EvtStreamRun(ACXSTREAM Stream)
{
    STREAM_CONTEXT *streamCtx = StreamContext(Stream);
    ULONGLONG skippedFrames;
    ULONGLONG now;

    if (streamCtx->Running) {
        return STATUS_SUCCESS;
    }
    if (streamCtx->Timer == NULL || streamCtx->Shape.count == 0) {
        return STATUS_INVALID_DEVICE_STATE;
    }
    /* Goes on from where it paused; the first time, from frame 0. */
    now = Now();
    streamCtx->StartTicks = pattie_packet_resume(&streamCtx->Shape, streamCtx->PausedFrames, now);
    streamCtx->Passes = 0;
    streamCtx->LatePasses = 0;
    streamCtx->Stalls = 0;
    streamCtx->MaxLatenessTicks = 0;
    streamCtx->TotalLatenessTicks = 0;
    streamCtx->EarlyPasses = 0;
    streamCtx->OnTimePasses = 0;
    streamCtx->SpacedPasses = 0;
    streamCtx->HeldPasses = 0;
    streamCtx->MissingPackets = 0;
    streamCtx->HeldSince = 0;
    skippedFrames = SkipStaleCapture(streamCtx); /* before the timer is armed */
    TraceLoggingWrite(TraceProvider, "StreamRun", TraceLoggingLevel(TRACE_LEVEL_INFO),
                      TraceLoggingUInt32(streamCtx->Device->DeviceId, "DeviceId"),
                      TraceLoggingUInt64(skippedFrames, "StaleFramesSkipped"));
    InterlockedExchange64(&streamCtx->CurrentPacketStart, (LONG64)now);
    streamCtx->Running = TRUE;
    ScheduleNextPass(streamCtx, 0);
    return STATUS_SUCCESS;
}

static NTSTATUS EvtStreamPause(ACXSTREAM Stream)
{
    STREAM_CONTEXT *streamCtx = StreamContext(Stream);
    ULONGLONG at;

    if (!streamCtx->Running) {
        return STATUS_SUCCESS;
    }
    /* Before Running clears, so a position asked for during the wait never goes back. */
    streamCtx->PausedFrames = Position(streamCtx, &at);
    streamCtx->Running = FALSE; /* an in-flight pass won't re-arm */
    (void)WdfTimerStop(streamCtx->Timer, TRUE); /* waits for that pass */
    TraceStreamStopped(streamCtx, "Pause");
    return STATUS_SUCCESS;
}

static NTSTATUS EvtStreamGetHwLatency(ACXSTREAM Stream, ULONG *FifoSize, ULONG *Delay)
{
    UNREFERENCED_PARAMETER(Stream);
    *FifoSize = 0; /* no hardware between the packets and the Ring */
    *Delay = 0;
    return STATUS_SUCCESS;
}

static VOID FreePacketBuffers(STREAM_CONTEXT *StreamCtx)
{
    for (ULONG i = 0; i < MAX_PACKETS; i++) {
        if (StreamCtx->Packets[i] != NULL) {
            ExFreePoolWithTag(StreamCtx->Packets[i], POOL_TAG);
            StreamCtx->Packets[i] = NULL;
        }
    }
    StreamCtx->Shape.count = 0;
}

static VOID EvtStreamFreeRtPackets(ACXSTREAM Stream, PACX_RTPACKET Packets, ULONG PacketCount)
{
    for (ULONG i = 0; i < PacketCount; i++) {
        if (Packets[i].RtPacketBuffer.u.MdlType.Mdl != NULL) {
            IoFreeMdl(Packets[i].RtPacketBuffer.u.MdlType.Mdl);
        }
    }
    ExFreePoolWithTag(Packets, POOL_TAG);
    FreePacketBuffers(StreamContext(Stream));
}

/*
 * Page-aligned, zeroed packets (as in Microsoft's ACX sample): packet 0 ends on
 * a page boundary and packet 1 starts on one, so no other kernel memory is ever
 * mapped into the audio engine.
 */
static NTSTATUS EvtStreamAllocateRtPackets(ACXSTREAM Stream, ULONG PacketCount, ULONG PacketSize,
                                           PACX_RTPACKET *Packets)
{
    STREAM_CONTEXT *streamCtx = StreamContext(Stream);
    PACX_RTPACKET packets;
    ULONG allocation;
    NTSTATUS status;

    *Packets = NULL;
    if (PacketCount == 0 || PacketCount > MAX_PACKETS || PacketSize == 0 ||
        PacketSize % streamCtx->BytesPerFrame != 0) {
        return STATUS_INVALID_PARAMETER;
    }
    status = RtlULongAdd(PacketSize, PAGE_SIZE - 1, &allocation);
    if (!NT_SUCCESS(status)) {
        return status;
    }
    allocation = (allocation / PAGE_SIZE) * PAGE_SIZE;

    /*
     * CodeQL's padding check doesn't know ExAllocatePool2 zeroes the allocation
     * (no POOL_FLAG_UNINITIALIZED), padding included; and the array goes to ACX,
     * never to user mode. Microsoft's ACX sample allocates it the same way.
     */
    /* codeql[cpp/paddingbyteinformationdisclosure] */
    packets = (PACX_RTPACKET)ExAllocatePool2(POOL_FLAG_NON_PAGED,
                                             sizeof(ACX_RTPACKET) * PacketCount, POOL_TAG);
    if (packets == NULL) {
        return STATUS_INSUFFICIENT_RESOURCES;
    }

    for (ULONG i = 0; i < PacketCount; i++) {
        PMDL mdl;

        ACX_RTPACKET_INIT(&packets[i]);
        streamCtx->Packets[i] = ExAllocatePool2(POOL_FLAG_NON_PAGED, allocation, POOL_TAG);
        if (streamCtx->Packets[i] == NULL) {
            status = STATUS_INSUFFICIENT_RESOURCES;
            break;
        }
        mdl = IoAllocateMdl(streamCtx->Packets[i], allocation, FALSE, TRUE, NULL);
        if (mdl == NULL) {
            status = STATUS_INSUFFICIENT_RESOURCES;
            break;
        }
        MmBuildMdlForNonPagedPool(mdl);
        WDF_MEMORY_DESCRIPTOR_INIT_MDL(&packets[i].RtPacketBuffer, mdl, allocation);
        packets[i].RtPacketSize = PacketSize;
        packets[i].RtPacketOffset = i == 0 ? allocation - PacketSize : 0;
    }
    if (!NT_SUCCESS(status)) {
        EvtStreamFreeRtPackets(Stream, packets, PacketCount);
        return status;
    }

    streamCtx->Shape.count = PacketCount;
    streamCtx->Shape.frames = PacketSize / streamCtx->BytesPerFrame;
    streamCtx->PacketSize = PacketSize;
    streamCtx->FirstPacketOffset = allocation - PacketSize;

    /* The engine's buffering: PacketCount packets of PacketFrames each. */
    TraceLoggingWrite(TraceProvider, "PacketsAllocated", TraceLoggingLevel(TRACE_LEVEL_INFO),
                      TraceLoggingUInt32(streamCtx->Device->DeviceId, "DeviceId"),
                      TraceLoggingUInt32(PacketCount, "PacketCount"),
                      TraceLoggingUInt32(PacketSize, "PacketBytes"),
                      TraceLoggingUInt32(streamCtx->Shape.frames, "PacketFrames"));
    *Packets = packets;
    return STATUS_SUCCESS;
}

static NTSTATUS EvtStreamGetCurrentPacket(ACXSTREAM Stream, PULONG CurrentPacket)
{
    *CurrentPacket = (ULONG)InterlockedCompareExchange(&StreamContext(Stream)->CurrentPacket, 0, 0);
    return STATUS_SUCCESS;
}

static NTSTATUS EvtStreamGetCapturePacket(ACXSTREAM Stream, PULONG LastCapturePacket,
                                          PULONGLONG QPCPacketStart, PBOOLEAN MoreData)
{
    STREAM_CONTEXT *streamCtx = StreamContext(Stream);

    *LastCapturePacket =
        pattie_packet_captured((ULONG)InterlockedCompareExchange(&streamCtx->CurrentPacket, 0, 0));
    *QPCPacketStart = (ULONGLONG)InterlockedCompareExchange64(&streamCtx->LastPacketStart, 0, 0);
    *MoreData = FALSE;
    return STATUS_SUCCESS;
}

/* The engine must fill exactly the next packet (pattie_packet_reported). */
static NTSTATUS EvtStreamSetRenderPacket(ACXSTREAM Stream, ULONG Packet, ULONG Flags,
                                         ULONG EosPacketLength)
{
    STREAM_CONTEXT *streamCtx = StreamContext(Stream);
    ULONG current = (ULONG)InterlockedCompareExchange(&streamCtx->CurrentPacket, 0, 0);
    pattie_packet_report report = pattie_packet_reported(current, Packet);

    UNREFERENCED_PARAMETER(Flags);
    UNREFERENCED_PARAMETER(EosPacketLength);

    if (report == PATTIE_PACKET_ENDED) {
        return STATUS_DATA_LATE_ERROR;
    }
    if (report == PATTIE_PACKET_TOO_EARLY) {
        return STATUS_DATA_OVERRUN;
    }
    InterlockedExchange(&streamCtx->WrittenPacket[Packet % MAX_PACKETS], (LONG)Packet);
    InterlockedExchange(&streamCtx->Reports, 1);
    return report == PATTIE_PACKET_PLAYING ? STATUS_DATA_LATE_ERROR : STATUS_SUCCESS;
}

static NTSTATUS EvtStreamGetPresentationPosition(ACXSTREAM Stream, PULONGLONG PositionInBlocks,
                                                 PULONGLONG QPCPosition)
{
    /* One block is one frame, every channel. */
    *PositionInBlocks = Position(StreamContext(Stream), QPCPosition);
    return STATUS_SUCCESS;
}
