// Reading a Speaker's audio: read(), iteration, and what they return.

import assert from 'node:assert/strict';
import { test } from 'node:test';
import { setTimeout as sleep } from 'node:timers/promises';

import { Speaker } from '@pattie/pattie';
import { BACKEND, FakeBackend } from '#testing';

import { ramp } from './system.ts';

test('read resolves with what the system played, as soon as it plays', async () => {
    const backend = new FakeBackend();
    using speaker = new Speaker('Agent Speaker', { [BACKEND]: backend });
    const played = ramp(480);
    setTimeout(() => backend.systemWrite(speaker.id, played), 20);

    const heard = await speaker.read();

    assert.ok(heard instanceof Float32Array);
    assert.deepEqual(heard, played);
});

test('a speaker with a 16-bit PCM format returns an Int16Array at its rate', async () => {
    const backend = new FakeBackend();
    using speaker = new Speaker('Agent Speaker', {
        format: { rate: 16_000, encoding: 'pcm16' },
        [BACKEND]: backend,
    });
    backend.systemWrite(speaker.id, new Float32Array(2_400).fill(0.5)); // 50 ms

    const heard = await speaker.read();

    assert.ok(heard instanceof Int16Array);
    // 50 ms at 16 kHz, less what the resampler holds back for its next read.
    assert.ok(heard.length > 700 && heard.length <= 800, `${heard.length} samples`);
    assert.deepEqual([speaker.rate, speaker.channels], [48_000, 1]);
});

test('for await yields what is played, and ends when the speaker is closed', async () => {
    const backend = new FakeBackend();
    const speaker = new Speaker('Agent Speaker', { [BACKEND]: backend });
    backend.systemWrite(speaker.id, ramp(480));

    const chunks: Float32Array[] = [];
    for await (const chunk of speaker) {
        chunks.push(chunk);
        // Once the loop waits for more: on a busy machine the first read alone
        // can take 250 ms.
        setTimeout(() => speaker.close(), 20);
    }

    assert.equal(chunks.length, 1);
    assert.deepEqual(chunks[0], ramp(480));
});

test('close() ends a read nobody plays to at once, with nothing', async () => {
    const speaker = new Speaker('Agent Speaker', { [BACKEND]: new FakeBackend() });
    const reading = speaker.read();
    await sleep(20);

    const closedAt = performance.now();
    speaker.close();
    const heard = await reading;

    assert.equal(heard.length, 0);
    // Without the close it would wait for good; a busy machine alone can take 100 ms.
    assert.ok(performance.now() - closedAt < 5_000);
});

test('an AbortSignal ends a read', async () => {
    using speaker = new Speaker('Agent Speaker', { [BACKEND]: new FakeBackend() });

    await assert.rejects(
        speaker.read({ signal: AbortSignal.timeout(30) }),
        (error: unknown) => error instanceof DOMException && error.name === 'TimeoutError',
    );
});

test('values({ signal }) yields what is played, until the signal aborts, and leaves the speaker open', async () => {
    const backend = new FakeBackend();
    using speaker = new Speaker('Agent Speaker', { [BACKEND]: backend });
    backend.systemWrite(speaker.id, ramp(480));
    const controller = new AbortController();

    const chunks: Float32Array[] = [];
    await assert.rejects(
        (async () => {
            for await (const chunk of speaker.values({ signal: controller.signal })) {
                chunks.push(chunk);
                controller.abort(); // nothing more is played, so only this ends the loop
            }
        })(),
        (error: unknown) => error instanceof DOMException && error.name === 'AbortError',
    );

    assert.deepEqual(chunks, [ramp(480)]);
    assert.equal(speaker.closed, false);
});

test("audio that arrives as a read is aborted is the next read's, not lost", async () => {
    const backend = new FakeBackend();
    using speaker = new Speaker('Agent Speaker', { [BACKEND]: backend });
    const controller = new AbortController();
    const aborted = speaker.read({ signal: controller.signal });
    await sleep(20);

    // The wait is in its thread: it sees the abort only at the end of its 100 ms.
    controller.abort();
    backend.systemWrite(speaker.id, ramp(480));
    await assert.rejects(aborted, { name: 'AbortError' });
    const next = speaker.readTimed({ signal: AbortSignal.timeout(5_000) });

    const { data, firstAt } = await next;
    assert.deepEqual(data, ramp(480));
    assert.ok(firstAt !== null && firstAt <= performance.now());
});

test('audio an aborted read left keeps its place among reads at once', async () => {
    const backend = new FakeBackend();
    using speaker = new Speaker('Agent Speaker', { [BACKEND]: backend });
    const controller = new AbortController();
    const aborted = speaker.read({ signal: controller.signal });
    const second = speaker.read({ signal: AbortSignal.timeout(5_000) });
    await sleep(20);

    controller.abort();
    backend.systemWrite(speaker.id, ramp(480));
    await assert.rejects(aborted, { name: 'AbortError' });
    backend.systemWrite(speaker.id, new Float32Array(480).fill(0.5));

    assert.deepEqual(await second, ramp(480));
    assert.deepEqual(await speaker.read(), new Float32Array(480).fill(0.5));
});
