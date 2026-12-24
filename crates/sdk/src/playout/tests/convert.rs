//! A Playout fed in another audio format.

use super::*;

#[test]
fn a_playout_from_another_format_converts_what_is_pushed() {
    let backend = FakeBackend::new().unwrap();
    let mic = Device::builder()
        .name("Agent Mic")
        .backend(backend.backend())
        .create()
        .unwrap();
    let pcm_24k = AudioFormat {
        rate: 24_000,
        channels: 1,
        encoding: crate::Encoding::I16,
    };
    let playout = Playout::manual(mic.inner().clone(), pcm_24k).unwrap();
    let bytes: Vec<u8> =
        (0..12_000i32) // half a second
            .flat_map(|i| i16::try_from(i % 1_000 * 20).unwrap().to_le_bytes())
            .collect();
    let mut expected = Vec::new();
    Converter::new(pcm_24k, AudioFormat::DEVICE)
        .unwrap()
        .convert(&bytes, &mut expected);

    // Pieces that split samples, as a model's audio deltas may.
    for piece in bytes.chunks(333) {
        playout.push_bytes(piece);
    }
    let queued: Vec<u8> = playout
        .shared
        .lock()
        .queue
        .iter()
        .flat_map(|sample| sample.to_le_bytes())
        .collect();

    assert_eq!(playout.queued_frames(), 24_000);
    assert_eq!(queued, expected);
}

/// A Microphone and a playout fed 16-bit PCM at the Device's own rate, so what
/// comes out is each sample over 32,768, exactly.
#[expect(
    clippy::unwrap_used,
    reason = "a test helper: a failure should stop the test loudly"
)]
fn pcm16_setup() -> (FakeBackend, Device, Playout) {
    let (backend, mic, playout, _) = setup();
    drop(playout); // gives the writer slot back
    let pcm16 = AudioFormat {
        encoding: crate::Encoding::I16,
        ..AudioFormat::DEVICE
    };
    let playout = Playout::manual(mic.inner().clone(), pcm16).unwrap();
    (backend, mic, playout)
}

#[test]
fn an_odd_byte_at_the_end_of_a_reply_does_not_shift_the_next_one() {
    let (backend, mic, playout) = pcm16_setup();

    // 0.5, then the first byte of a sample whose second never comes.
    playout.push_reply_bytes("item_1", &[0x00, 0x40, 0x7F]);
    playout.push_reply_bytes("item_2", &[0x00, 0x20, 0x00, 0xE0]); // 0.25, -0.25
    playout.shared.pump();

    assert_eq!(
        backend.system_read(mic.id(), 3),
        Some(vec![0.5, 0.25, -0.25])
    );
}

#[test]
fn a_reply_pushed_a_byte_at_a_time_keeps_every_sample() {
    let (backend, mic, playout) = pcm16_setup();

    for byte in [0x00, 0x40, 0x00, 0x20, 0x00, 0xE0] {
        playout.push_reply_bytes("item_1", &[byte]);
    }
    playout.shared.pump();

    assert_eq!(
        backend.system_read(mic.id(), 3),
        Some(vec![0.5, 0.25, -0.25])
    );
}

#[test]
fn pushing_no_bytes_starts_no_reply() {
    let (backend, mic, playout) = pcm16_setup();

    playout.push_reply_bytes("item_1", &[0x00, 0x40, 0x00]);
    playout.push_reply_bytes("item_2", &[]);
    playout.push_reply_bytes("item_1", &[0x20]); // the rest of its last sample
    playout.shared.pump();

    assert_eq!(backend.system_read(mic.id(), 2), Some(vec![0.5, 0.25]));
}
