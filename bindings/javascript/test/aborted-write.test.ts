// The write() after one that never finished: aborted by its signal, or refused.
// What's left of the unfinished one must not end up in front of the next.

import assert from 'node:assert/strict';
import { test } from 'node:test';
import { setImmediate as turn } from 'node:timers/promises';

import { PattieError } from '@pattie/pattie';

import { converted, FORMATS, noise, OWN_48K, PCM_24K, recorded } from './recorded.ts';

/** Holds the event loop until `done`, or for `most` milliseconds. */
function busyUntil(done: () => boolean, most: number): void {
    const end = performance.now() + most;
    while (!done() && performance.now() < end) continue;
}

const DEFAULT_MIC = { rate: 48_000, channels: 1 };
/** 100 ms of a model's audio. */
const NEXT = noise(4_800, 'pcm16');
const NEXT_HEARD = converted(NEXT, PCM_24K, OWN_48K);

for (const [name, format, device] of FORMATS) {
    const own = { ...device, encoding: 'f32' } as const;
    const second = format.rate * format.channels * { f32: 4, pcm16: 2, ulaw: 1 }[format.encoding];

    test(`the write after an aborted one starts clean: ${name}`, async () => {
        using system = recorded(format, device);
        const { mic } = system;
        const next = noise(Math.floor(second / 10 / 32) * 32, format.encoding);
        // Cut within a frame before the aborted write, in it, or both.
        for (const [before, aborted] of [
            [0, 1],
            [1, 0],
            [3, 2],
        ] as const) {
            await system.listen(mic.write(noise(before, format.encoding)));
            const abort = new AbortController();
            const writing = mic.write(noise(second * 2 + aborted, format.encoding), abort);
            while (mic.stats.bufferedFrames === 0) await turn();
            abort.abort();
            await assert.rejects(writing, { name: 'AbortError' });
            await system.listen(Promise.resolve());
            system.heard();

            const written = await system.listen(mic.write(next));

            const expected = converted(next, format, own);
            assert.equal(written, expected.length / 4 / device.channels);
            assert.ok(system.heard().equals(expected), `${before} and ${aborted} bytes over`);
        }
    });
}

test('an aborted write waiting its turn writes nothing, and the next is heard whole', async () => {
    using system = recorded(PCM_24K, DEFAULT_MIC);
    const [first, next] = [noise(24_000, 'pcm16'), noise(4_800, 'pcm16')];
    const abort = new AbortController();
    const writing = system.mic.write(first);
    const aborted = system.mic.write(noise(24_001, 'pcm16'), abort);
    const last = system.mic.write(next);
    abort.abort();

    const outcome = assert.rejects(aborted, { name: 'AbortError' });
    assert.deepEqual(await system.listen(Promise.all([writing, last])), [24_000, 4_800]);
    await outcome;

    const expected = [first, next].map((audio) => converted(audio, PCM_24K, OWN_48K));
    assert.ok(system.heard().equals(Buffer.concat(expected)));
});

test('a write aborted just after its last frame went in leaves nothing for the next', async () => {
    using system = recorded(PCM_24K, DEFAULT_MIC);
    const { mic } = system;
    const abort = new AbortController();
    // It fits, so the Device's thread is soon done with it. JavaScript, busy here, only
    // finds out after the abort.
    const writing = mic.write(noise(481, 'pcm16'), abort);
    busyUntil(() => mic.stats.bufferedFrames === 480, 5_000);
    busyUntil(() => false, 5);
    abort.abort();
    const next = mic.write(NEXT); // asked for before the abort is even reported

    await assert.rejects(writing, { name: 'AbortError' });
    assert.equal(await system.listen(next), 4_800);

    assert.ok(
        system
            .heard()
            .subarray(480 * 4)
            .equals(NEXT_HEARD),
    );
});

test("a write made in the app's own abort listener starts clean", async () => {
    using system = recorded(PCM_24K, DEFAULT_MIC);
    const { mic } = system;
    const abort = new AbortController();
    let next: Promise<number> | undefined;
    // Added before the write's own, so it runs first, with that write done by then.
    abort.signal.addEventListener('abort', () => {
        next = mic.write(NEXT);
        busyUntil(() => mic.stats.bufferedFrames > 480, 1_000);
    });
    const writing = mic.write(noise(481, 'pcm16'), abort);
    busyUntil(() => mic.stats.bufferedFrames === 480, 5_000);
    busyUntil(() => false, 5);
    abort.abort();

    await assert.rejects(writing, { name: 'AbortError' });
    await system.listen(Promise.resolve(next));

    assert.ok(
        system
            .heard()
            .subarray(480 * 4)
            .equals(NEXT_HEARD),
    );
});

test('a write aborted in a later piece leaves nothing for the next', async () => {
    using system = recorded(PCM_24K, DEFAULT_MIC);
    const { mic, pull } = system;
    const abort = new AbortController();
    const writing = mic.write(noise(24_000 * 2 + 1, 'pcm16'), abort);
    for (let taken = 0; taken < 30_000; await turn()) taken += pull();
    abort.abort();
    await assert.rejects(writing, { name: 'AbortError' });
    await system.listen(Promise.resolve());
    system.heard();

    await system.listen(mic.write(NEXT));

    assert.ok(system.heard().equals(NEXT_HEARD));
});

for (const how of ['write', 'writeNowait'] as const) {
    test(`a write whose signal had aborted already starts the next ${how}() clean`, async () => {
        // A reply's chunks share one signal. The first ends within a sample, the reply is
        // interrupted, and the second, with the rest of that sample, is never written.
        using system = recorded(PCM_24K, DEFAULT_MIC);
        const { mic } = system;
        const abort = new AbortController();
        await system.listen(mic.write(noise(481, 'pcm16'), abort));
        abort.abort();
        await assert.rejects(mic.write(noise(479, 'pcm16'), abort), { name: 'AbortError' });
        system.heard();

        await system.listen(Promise.resolve(mic[how](NEXT.subarray(0, 960))));

        const expected = converted(NEXT.subarray(0, 960), PCM_24K, OWN_48K);
        assert.ok(system.heard().equals(expected));
    });
}

test('a refused writeNowait() leaves the clean start to the next write', async () => {
    using system = recorded(PCM_24K, DEFAULT_MIC);
    const { mic } = system;
    const abort = new AbortController();
    await system.listen(mic.write(noise(481, 'pcm16'), abort));
    abort.abort();
    await assert.rejects(mic.write(noise(479, 'pcm16'), abort), { name: 'AbortError' });
    system.heard();
    const idle = mic.waitForPlayout(); // it has the writer until JavaScript hears it's done
    assert.throws(
        () => mic.writeNowait(NEXT),
        (error: unknown) => error instanceof PattieError && error.code === 'ALREADY_TAKEN',
    );
    await idle;

    await system.listen(mic.write(NEXT));

    assert.ok(system.heard().equals(NEXT_HEARD));
});

test("a refused write's signal, aborted later, doesn't cut the writes after it", async () => {
    using system = recorded(PCM_24K, DEFAULT_MIC);
    const { mic } = system;
    const abort = new AbortController();
    const playout = mic.playout();
    await assert.rejects(
        mic.write(NEXT, abort),
        (error: unknown) => error instanceof PattieError && error.code === 'ALREADY_TAKEN',
    );
    playout.close();
    abort.abort();
    await system.listen(Promise.resolve());
    system.heard(); // the playout's own silence
    const audio = NEXT.subarray(0, 960);

    // Cut within a sample: both halves must be joined.
    for (const part of [audio.subarray(0, 481), audio.subarray(481)]) {
        mic.writeNowait(part);
        await system.listen(Promise.resolve());
    }

    assert.ok(system.heard().equals(converted(audio, PCM_24K, OWN_48K)));
});

test("an aborted write rejects with the signal's own reason, whatever it says", async () => {
    using system = recorded(PCM_24K, DEFAULT_MIC);
    const abort = new AbortController();
    const reason = new Error('TOO_SLOW: like a code of the native module');
    const writing = system.mic.write(noise(48_000, 'pcm16'), abort);
    abort.abort(reason);

    await assert.rejects(writing, (error: unknown) => error === reason);
});

test('an aborted call changes nothing for writes asked for before it', async () => {
    using system = recorded(PCM_24K, DEFAULT_MIC);
    const { mic } = system;
    const audio = noise(24_000, 'pcm16');
    const first = mic.write(audio.subarray(0, 12_001));
    const second = mic.write(audio.subarray(12_001));
    const refused = assert.rejects(mic.write(NEXT, { signal: AbortSignal.abort() }), {
        name: 'AbortError',
    });

    await system.listen(Promise.all([first, second]));
    await refused;

    assert.ok(system.heard().equals(converted(audio, PCM_24K, OWN_48K)));
});

for (const how of ['write', 'writeNowait'] as const) {
    test(`a ${how}() refused as ALREADY_TAKEN leaves nothing behind for the next`, async () => {
        using system = recorded(PCM_24K, DEFAULT_MIC);
        const { mic } = system;
        const voice = mic.playout();
        await assert.rejects(
            async () => mic[how](noise(4_801, 'pcm16')),
            (error: unknown) => error instanceof PattieError && error.code === 'ALREADY_TAKEN',
        );
        voice.close();
        await system.listen(Promise.resolve()); // the playout's silence
        system.heard();
        const audio = noise(4_800, 'pcm16');

        await system.listen(mic.write(audio));

        assert.ok(system.heard().equals(converted(audio, PCM_24K, OWN_48K)));
    });
}
