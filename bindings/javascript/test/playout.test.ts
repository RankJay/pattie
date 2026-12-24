// A Microphone's Playout: push replies as fast as a model sends them,
// interrupt() the moment someone talks over it (barge-in).

import assert from 'node:assert/strict';
import { test } from 'node:test';
import { setTimeout as sleep } from 'node:timers/promises';

import { Microphone, PattieError } from '@pattie/pattie';
import { BACKEND, FakeBackend } from '#testing';

import { collectGarbage, pullInBackground } from './system.ts';

const isCode = (code: string) => (error: unknown) =>
    error instanceof PattieError && error.code === code;

test('push queues a reply at once, and interrupt() says how much of it was heard', async () => {
    const backend = new FakeBackend();
    using mic = new Microphone('Agent Mic', { [BACKEND]: backend });
    using playout = mic.playout();

    assert.equal(playout.push(new Float32Array(48_000), { reply: 'greeting' }), 48_000); // 1 s
    using _system = pullInBackground(backend, mic.id);
    while (mic.playedMs < 50) await sleep(5);
    const interrupted = playout.interrupt();

    assert.equal(interrupted.reply, 'greeting');
    assert.ok(interrupted.heardFrames > 0 && interrupted.heardFrames < 48_000);
    // What's in the Ring already (at most the lead, about 20 ms) still plays.
    const stillPlaying = 48_000 - interrupted.heardFrames - interrupted.discardedFrames;
    assert.ok(stillPlaying >= 0 && stillPlaying <= 2_400, `${stillPlaying} frames still playing`);
    assert.equal(interrupted.heardMs, Math.floor((interrupted.heardFrames * 1_000) / 48_000));
    assert.ok(Object.isFrozen(interrupted));
    assert.equal(playout.queuedFrames, 0);
});

test('a playout or a live writer keeps its microphone from being garbage collected', async () => {
    const backend = new FakeBackend();
    // What a helper function returns: nothing else holds the Microphones.
    using playout = new Microphone('Agent Mic', { [BACKEND]: backend }).playout();
    using live = new Microphone('Relay Mic', { [BACKEND]: backend }).liveWriter();

    await collectGarbage();

    assert.equal(playout.push(new Float32Array(480)), 480);
    assert.equal(live.push(new Float32Array(480)), 480);
});

test('waitIdle resolves once everything pushed has been heard', async () => {
    const backend = new FakeBackend();
    using mic = new Microphone('Agent Mic', {
        format: { rate: 24_000, encoding: 'pcm16' },
        [BACKEND]: backend,
    });
    using playout = mic.playout();
    playout.push(new Int16Array(2_400)); // 100 ms
    using _system = pullInBackground(backend, mic.id);

    assert.equal(await playout.waitIdle(), true);
});

test('an odd byte at the end of a reply does not garble the next one', async () => {
    const backend = new FakeBackend();
    using mic = new Microphone('Agent Mic', {
        format: { rate: 48_000, encoding: 'pcm16' },
        [BACKEND]: backend,
    });
    using playout = mic.playout();
    const pcm16 = (level: number, frames: number) =>
        Buffer.from(new Int16Array(frames).fill(level).buffer);
    playout.push(Buffer.concat([pcm16(16_384, 480), Buffer.of(0x7f)]), { reply: 'item_1' });
    playout.push(pcm16(8_192, 480), { reply: 'item_2' });
    using system = pullInBackground(backend, mic.id);

    assert.equal(await playout.waitIdle(), true);

    assert.deepEqual(
        system.heard.filter((sample) => sample !== 0),
        [...Array.from({ length: 480 }, () => 0.5), ...Array.from({ length: 480 }, () => 0.25)],
    );
});

test('a microphone has one writer: write() or a playout, not both', async () => {
    using mic = new Microphone('Agent Mic', { [BACKEND]: new FakeBackend() });
    mic.writeNowait(new Float32Array(480));

    assert.throws(() => mic.playout(), isCode('ALREADY_TAKEN'));
});

test('closing the microphone ends its playout and a waitIdle in progress', async () => {
    const mic = new Microphone('Agent Mic', { [BACKEND]: new FakeBackend() });
    const playout = mic.playout();
    playout.push(new Float32Array(48_000));
    const waiting = playout.waitIdle();
    await sleep(20);

    mic.close();

    assert.equal(await waiting, false);
    assert.throws(() => playout.push(new Float32Array(480)), isCode('CLOSED'));
});

test('close() with a waitIdle in progress gives the writer back at once', async () => {
    using mic = new Microphone('Agent Mic', { [BACKEND]: new FakeBackend() });
    const playout = mic.playout();
    playout.push(new Float32Array(48_000)); // nobody pulls: never idle
    const waiting = playout.waitIdle();
    await sleep(20);

    playout.close();

    // The next reply's playout, made before the wait has settled.
    using next = mic.playout();
    assert.equal(next.queuedFrames, 0);
    assert.equal(await waiting, false);
});

test('closing the microphone with a waitIdle in progress frees its name at once', async () => {
    const backend = new FakeBackend();
    const mic = new Microphone('Agent Mic', { [BACKEND]: backend });
    const playout = mic.playout();
    playout.push(new Float32Array(48_000));
    const waiting = playout.waitIdle();
    await sleep(20);

    mic.close();

    using _again = new Microphone('Agent Mic', { [BACKEND]: backend });
    assert.equal(await waiting, false);
});
