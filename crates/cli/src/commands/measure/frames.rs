//! measure frames: WASAPI renders numbered frames to a Speaker; the reader checks
//! each arrives once and in order, and compares the Device's clock (ADR 0022)
//! with WASAPI's for the same frames.

use super::*;

pub(super) fn measure_frames(
    name: &str,
    duration: Duration,
    format: DeviceFormat,
) -> Result<(), String> {
    let (speaker, mut rx, endpoint) = open_speaker(name, format)?;
    let stop = Arc::new(AtomicBool::new(false));
    let clock = Arc::new(Mutex::new(Vec::new()));
    let render = {
        let (stop, clock) = (stop.clone(), clock.clone());
        thread::spawn(move || render_frame_numbers(endpoint, &stop, &clock))
    };

    let stats_before = speaker.stats();
    let start = Instant::now();
    let (rate, channels) = (u64::from(format.rate), usize::from(format.channels));
    let mut buffer = vec![0.0f32; (rate / 10) as usize * channels];
    let mut checker = Checker::new(channels);
    let mut arrivals = Vec::new();
    let mut read = 0u64;
    println!(
        "measuring for {} s (numbered frames) ...",
        duration.as_secs()
    );
    while start.elapsed() < duration {
        let timed = rx
            .read_timed(&mut buffer, start + duration)
            .map_err(|e| e.to_string())?;
        let (read_at, first_hns) = read_times(&timed);
        read += timed.frames as u64;
        let mut noted = false;
        for (i, frame) in buffer[..timed.frames * channels]
            .chunks_exact(channels)
            .enumerate()
        {
            let Some(n) = checker.take(frame) else {
                continue;
            };
            // One arrival per read: the first numbered frame in it.
            if let (false, Some(first)) = (noted, first_hns) {
                arrivals.push(Arrival {
                    frame: n,
                    stamped_hns: first + frames_to_hns(i as u64, rate),
                    delivered_hns: read_at,
                });
                noted = true;
            }
        }
    }
    let stats_after = speaker.stats();
    stop.store(true, Ordering::Relaxed);
    let written = render
        .join()
        .map_err(|_| "render thread panicked".to_string())??;

    println!();
    println!("== frames: {written} written by WASAPI, {read} read by the app");
    report_integrity(&checker, rate);
    println!(
        "glitches: {} Gap frames, {} Overflow frames during the run",
        stats_after.gap_frames - stats_before.gap_frames,
        stats_after.overflow_frames - stats_before.overflow_frames
    );
    report_clocks(&clock.lock().unwrap(), &arrivals, rate);
    Ok(())
}

/// Whether every frame arrived once and in order, and where it didn't.
fn report_integrity(checker: &Checker, rate: u64) {
    let i = &checker.integrity;
    println!(
        "integrity: {} in order; {} skips ({} frames); {} repeats ({} frames); \
         {} silences ({} frames); {} garbled",
        i.in_order,
        i.skips,
        i.skipped_frames,
        i.repeats,
        i.repeated_frames,
        i.silences,
        i.silent_frames,
        i.garbled_frames
    );
    for &(frame, step) in &checker.breaks {
        println!(
            "  break at frame {frame} ({:.3} s in): {step:+} frames",
            frame as f64 / rate as f64
        );
    }
}

/// The Device's clock and the reader's, each against WASAPI's for the same frames.
fn report_clocks(clock: &[ClockSample], arrivals: &[Arrival], rate: u64) {
    let (mut stamped, mut delivered) = frame_check::offsets_ms(clock, arrivals, rate);
    println!(
        "{} WASAPI clock samples, {} arrivals",
        clock.len(),
        arrivals.len()
    );
    println!(
        "Device clock minus WASAPI play time (ms) {}",
        spread(&mut stamped)
    );
    println!(
        "delivery minus WASAPI play time (ms)     {}",
        spread(&mut delivered)
    );
}
