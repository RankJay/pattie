// A write() of a long recording: converted a piece (about 200 ms) at a time, so
// neither listeners nor close() wait for all of it, and heard as if it were one.

import assert from 'node:assert/strict';
import { test } from 'node:test';
import { setImmediate as turn, setTimeout as sleep } from 'node:timers/promises';

import { Microphone } from '@pattie/pattie';
import { BACKEND, FakeBackend } from '#testing';

import { converted, FORMATS, noise, OWN_48K, PCM_24K, recorded } from './recorded.ts';

for (const [name, format, device] of FORMATS) {
    const own = { ...device, encoding: 'f32' } as const;
    const second = format.rate * format.channels * { f32: 4, pcm16: 2, ulaw: 1 }[format.encoding];

    test(`writes of any length are heard in order as one stream: ${name}`, async () => {
        using system = recorded(format, device);
        // Asked for together, cut anywhere: within a sample, a frame, a piece.
        const audio = noise(second + 1, format.encoding);
        const cuts = [0, 3, Math.floor(second * 0.65) + 1, Math.floor(second * 0.65) + 8];
        const writes = cuts.map((cut, i) => system.mic.write(audio.subarray(cut, cuts[i + 1])));

        const written = await system.listen(Promise.all(writes));

        const expected = converted(audio, format, own);
        assert.ok(system.heard().equals(expected), 'not the same audio');
        const frames = expected.length / 4 / device.channels;
        assert.equal(
            written.reduce((sum, count) => sum + count),
            frames,
        );
    });
}

test('close() never waits for a long recording to be converted', async () => {
    const recording = new Int16Array(24_000 * 300);
    const held: number[] = [];
    for (let i = 0; i < 5; i++) {
        const mic = new Microphone('Agent Mic', { format: PCM_24K, [BACKEND]: new FakeBackend() });
        const writing = mic.write(recording);
        await sleep(2); // the Device's thread is on it

        const closedAt = performance.now();
        mic.close();
        held.push(performance.now() - closedAt);
        assert.ok((await writing) <= 2_400);
    }
    // Converting all of it takes about 100 ms, and a piece about 0.1 (over a
    // second, and 5 ms, in a debug build). The median, for a busy machine.
    const median = held.sort((a, b) => a - b)[2] ?? Infinity;
    assert.ok(median < 40, `close() held the event loop for ${median.toFixed(1)} ms`);
});

test('a write closed in a later piece resolves with the frames that went in', async () => {
    using system = recorded(PCM_24K, { rate: 48_000, channels: 1 });
    const { mic, pull } = system;
    const audio = noise(48_000 * 3, 'pcm16');
    const writing = mic.write(audio);
    let taken = 0;
    while (taken < 30_000) {
        taken += pull(Math.min(480, 30_000 - taken));
        await turn();
    }
    // The listener stalls: the lead (some 50 ms) fills, and the write waits.
    await sleep(250);
    const lead = mic.stats.bufferedFrames;
    await sleep(50);
    assert.equal(mic.stats.bufferedFrames, lead);
    // It comes back: nothing was dropped or repeated.
    while (taken < 60_000) {
        taken += pull(Math.min(480, 60_000 - taken));
        await turn();
    }
    while (mic.stats.bufferedFrames < lead) await turn();

    mic.close();

    assert.equal(await writing, 60_000 + lead);
    assert.ok(system.heard().equals(converted(audio, PCM_24K, OWN_48K).subarray(0, 60_000 * 4)));
});
