// A microphone whose every written sample a test hears and compares, bit for bit.

import { setImmediate as turn } from 'node:timers/promises';

import { type AudioFormat, Converter, Microphone } from '@pattie/pattie';
import { BACKEND, FakeBackend } from '#testing';

/** What voice models send. */
export const PCM_24K = { rate: 24_000, encoding: 'pcm16', channels: 1 } as const;
/** A default microphone's own format. */
export const OWN_48K = { rate: 48_000, encoding: 'f32' } as const;

/** Bytes of loud noise in `encoding`, the same every run: a shift by one byte or channel shows. */
export function noise(bytes: number, encoding: string): Buffer {
    let seed = 7;
    const next = () => (seed = (seed * 48_271) % 2_147_483_647) / 2_147_483_647 - 0.5;
    if (encoding === 'f32') {
        return Buffer.from(Float32Array.from({ length: bytes / 4 + 1 }, next).buffer, 0, bytes);
    }
    return Buffer.from(Uint8Array.from({ length: bytes }, () => next() * 256));
}

/** A microphone, and the system taking only what's there, as fast as it comes. */
export function recorded(format: AudioFormat, device: { rate: number; channels: number }) {
    const backend = new FakeBackend();
    const mic = new Microphone('Agent Mic', { ...device, format, [BACKEND]: backend });
    const heard: Float32Array[] = [];
    /** Takes what's buffered, up to `most` frames: how many that was. */
    const pull = (most = 480): number => {
        const count = Math.min(most, mic.stats.bufferedFrames);
        const taken = count > 0 ? backend.systemRead(mic.id, count) : null;
        if (taken !== null) heard.push(taken);
        return count;
    };
    return {
        mic,
        pull,
        /** Listens until `writing` has settled and all of it was heard. */
        async listen<T>(writing: Promise<T>): Promise<T> {
            let settled = false;
            const over = () => (settled = true);
            writing.then(over, over);
            while (!settled || mic.stats.bufferedFrames > 0) {
                pull();
                await turn();
            }
            return writing;
        },
        /** All that was heard since the last call, as bytes (quick to compare). */
        heard: (): Buffer => Buffer.concat(heard.splice(0).map((part) => Buffer.from(part.buffer))),
        [Symbol.dispose]: () => mic.close(),
    };
}

/** What a new microphone makes of `audio`: the same conversion, in one go. */
export function converted(audio: Uint8Array, format: AudioFormat, device: AudioFormat): Buffer {
    return Buffer.from(new Converter(format, device).convert(audio).buffer);
}

/** Formats to write in, each with its microphone's rate and channels. */
export const FORMATS: [
    string,
    AudioFormat & { channels: number },
    { rate: number; channels: number },
][] = [
    ["a model's 16-bit PCM", PCM_24K, { rate: 48_000, channels: 1 }],
    [
        '44.1 kHz stereo',
        { rate: 44_100, encoding: 'pcm16', channels: 2 },
        { rate: 48_000, channels: 2 },
    ],
    [
        'telephone audio',
        { rate: 8_000, encoding: 'ulaw', channels: 1 },
        { rate: 48_000, channels: 1 },
    ],
    [
        "the Device's own stereo",
        { rate: 48_000, encoding: 'f32', channels: 2 },
        { rate: 48_000, channels: 2 },
    ],
    [
        '8 channels at 96 kHz',
        { rate: 48_000, encoding: 'pcm16', channels: 8 },
        { rate: 96_000, channels: 8 },
    ],
];
