//! The drift resampler's filter: a Kaiser-windowed sinc, tabulated by fraction.

use super::HALF;
use crate::audio::bessel::bessel_i0;
use std::sync::OnceLock;

/// Fractional positions the filter is tabulated at; it's interpolated between.
const PHASES: usize = 256;
const KAISER_BETA: f64 = 8.6;

/// `PHASES + 1` rows of `2 * HALF` coefficients: row `p` is the filter for a
/// fraction `p / PHASES` (the last row is the next sample's row 0). The same for
/// every rate and channel count, so the process works it out once (64 KB, about a
/// millisecond), at its first LiveWriter.
pub(super) fn table() -> &'static [f64] {
    static TABLE: OnceLock<Vec<f64>> = OnceLock::new();
    TABLE.get_or_init(|| {
        let taps = 2 * HALF;
        let peak = bessel_i0(KAISER_BETA);
        let mut table = vec![0.0f64; (PHASES + 1) * taps];
        for p in 0..=PHASES {
            let f = p as f64 / PHASES as f64;
            let row = &mut table[p * taps..(p + 1) * taps];
            for (k, coefficient) in row.iter_mut().enumerate() {
                // Distance from the output's position to input k: no rate change,
                // so the full band passes (cutoff at Nyquist) and the zero
                // fraction is exactly the input itself.
                let t = k as f64 - (HALF - 1) as f64 - f;
                let sinc = if t == 0.0 {
                    1.0
                } else {
                    (std::f64::consts::PI * t).sin() / (std::f64::consts::PI * t)
                };
                let edge = t / HALF as f64;
                let window = bessel_i0(KAISER_BETA * (1.0 - edge * edge).max(0.0).sqrt()) / peak;
                *coefficient = sinc * window;
            }
            // Unit gain at DC for every fraction.
            let sum: f64 = row.iter().sum();
            row.iter_mut().for_each(|c| *c /= sum);
        }
        table
    })
}
