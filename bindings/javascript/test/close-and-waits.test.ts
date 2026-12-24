// close() and waits: nothing waits forever, and nothing starves the app.

import assert from 'node:assert/strict';
import { pbkdf2 } from 'node:crypto';
import { test } from 'node:test';
import { setTimeout as sleep } from 'node:timers/promises';
import { promisify } from 'node:util';

import { Microphone, PattieError } from '@pattie/pattie';
import { BACKEND, FakeBackend } from '#testing';

const isCode = (code: string) => (error: unknown) =>
    error instanceof PattieError && error.code === code;
const isClosed = isCode('CLOSED');

test('close() ends a write nobody records at once, and it resolves with what it wrote', async () => {
    const mic = new Microphone('Agent Mic', { [BACKEND]: new FakeBackend() });
    // Nobody pulls: the lead fills, then the write waits for room forever.
    const writing = mic.write(new Float32Array(48_000));
    await sleep(50);

    const closedAt = performance.now();
    mic.close();
    const written = await writing;

    assert.ok(written > 0 && written <= 2_400, `${written} written`);
    assert.ok(performance.now() - closedAt < 50, 'the write ended at its piece, not at once');
});

test('after close() the name is free, and calls are CLOSED', async () => {
    const backend = new FakeBackend();
    const mic = new Microphone('Agent Mic', { [BACKEND]: backend });
    mic.close();
    mic.close(); // twice is fine

    using _again = new Microphone('Agent Mic', { [BACKEND]: backend });
    assert.throws(() => mic.writeNowait(new Float32Array(480)), isClosed);
    await assert.rejects(mic.write(new Float32Array(480)), isClosed);
});

test('a write or a wait asked for before close() resolves with what it managed', async () => {
    const mic = new Microphone('Agent Mic', { [BACKEND]: new FakeBackend() });
    // Closed before the Device's thread has got to the calls (or at the latest
    // while it's on the first): none of them rejects.
    const first = mic.write(new Float32Array(48_000));
    const second = mic.write(new Float32Array(480));
    const played = mic.waitForPlayout();
    mic.close();

    const written = await first;
    assert.ok(written >= 0 && written <= 2_400, `${written} written`);
    assert.equal(await second, 0);
    assert.equal(await played, false);
});

test('a call that never waits is ALREADY_TAKEN while a write is in progress, at once', async () => {
    const mic = new Microphone('Agent Mic', { [BACKEND]: new FakeBackend() });
    // Nobody pulls: the write goes on until close(), and a call that waited for
    // it would block the event loop, and so this test, for good.
    const writing = mic.write(new Float32Array(48_000));
    while (mic.stats.bufferedFrames === 0) await sleep(1);

    assert.throws(() => mic.writeNowait(new Float32Array(480)), isCode('ALREADY_TAKEN'));
    assert.throws(() => mic.playout(), isCode('ALREADY_TAKEN'));
    assert.throws(() => mic.liveWriter(), isCode('ALREADY_TAKEN'));

    mic.close();
    await writing;
});

test('a write counts as in progress from the moment it is asked for', async () => {
    // In the same tick, so before the Device's thread has got to the write.
    for (let i = 0; i < 20; i++) {
        const backend = new FakeBackend();
        using mic = new Microphone('Agent Mic', { [BACKEND]: backend });
        const writing = mic.write(new Float32Array(480).fill(0.5));

        assert.throws(() => mic.playout(), isCode('ALREADY_TAKEN'));
        assert.throws(() => mic.liveWriter(), isCode('ALREADY_TAKEN'));
        assert.throws(() => mic.writeNowait(new Float32Array(480)), isCode('ALREADY_TAKEN'));

        assert.equal(await writing, 480, 'the write asked for first goes in whole');
        assert.equal(mic.writeNowait(new Float32Array(480)), 480, 'free once it resolved');
        assert.equal(backend.systemRead(mic.id, 480)?.[0], 0.5, 'and is heard first');
    }
});

test('a waitForPlayout counts as in progress from the moment it is asked for', async () => {
    using mic = new Microphone('Agent Mic', { [BACKEND]: new FakeBackend() });
    const played = mic.waitForPlayout(); // nothing written: over at once

    assert.throws(() => mic.playout(), isCode('ALREADY_TAKEN'));

    assert.equal(await played, true);
    assert.equal(mic.writeNowait(new Float32Array(480)), 480);
});

test('an AbortSignal ends a write within a piece, and the microphone stays usable', async () => {
    const backend = new FakeBackend();
    using mic = new Microphone('Agent Mic', { [BACKEND]: backend });
    const startedAt = performance.now();

    // Nobody pulls, so only the signal ends it.
    await assert.rejects(
        mic.write(new Float32Array(48_000), { signal: AbortSignal.timeout(50) }),
        (error: unknown) => error instanceof DOMException && error.name === 'TimeoutError',
    );

    const took = performance.now() - startedAt;
    assert.ok(took < 5_000, `aborted after ${took.toFixed(0)} ms`);
    backend.systemRead(mic.id, 4_096);
    assert.ok(mic.writeNowait(new Float32Array(480)) > 0);
});

test('an AbortSignal already aborted rejects without writing', async () => {
    using mic = new Microphone('Agent Mic', { [BACKEND]: new FakeBackend() });
    const controller = new AbortController();
    controller.abort();

    await assert.rejects(
        mic.write(new Float32Array(480), { signal: controller.signal }),
        (error: unknown) => error instanceof DOMException && error.name === 'AbortError',
    );
    assert.equal(mic.stats.bufferedFrames, 0);
});

test('waits on many Devices leave libuv pool free for the app', async () => {
    const backend = new FakeBackend();
    // More Devices waiting than libuv's pool has threads (4).
    const mics = Array.from(
        { length: 6 },
        (_, i) => new Microphone(`Agent Mic ${i}`, { [BACKEND]: backend }),
    );
    const writes = mics.map((mic) => mic.write(new Float32Array(48_000)));
    await sleep(20);

    // pbkdf2 runs on libuv's pool: it would queue behind the waits if they used
    // it, for good, as nobody pulls. The limit is only for that: a busy machine
    // alone can take 350 ms.
    const hashed = promisify(pbkdf2)('secret', 'salt', 1, 32, 'sha256').then(() => 'hashed');
    const first = await Promise.race([hashed, sleep(5_000, 'starved', { ref: false })]);

    for (const mic of mics) mic.close();
    await Promise.all(writes);
    assert.equal(first, 'hashed');
});
