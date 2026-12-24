// Creating and closing Devices, and the errors that go with them.

import assert from 'node:assert/strict';
import { test } from 'node:test';

import { Microphone, PattieError, type PattieErrorCode } from '@pattie/pattie';
import { BACKEND, FakeBackend } from '#testing';

test('a second microphone with the same name is DUPLICATE_NAME, and says the fix', () => {
    const backend = new FakeBackend();
    using _mic = new Microphone('Agent Mic', { [BACKEND]: backend });

    assert.throws(
        () => new Microphone('Agent Mic', { [BACKEND]: backend }),
        (error: unknown) =>
            error instanceof PattieError &&
            error.code === 'DUPLICATE_NAME' &&
            error.message.includes('close the other one first'),
    );
});

test('a thirty-third microphone is TOO_MANY_DEVICES, and says the limit', () => {
    // 32 is the limit ADR 0030 sets, written out so a wrong limit fails here.
    const backend = new FakeBackend();
    const mics = Array.from(
        { length: 32 },
        (_, n) => new Microphone(`Mic ${n + 1}`, { [BACKEND]: backend }),
    );
    try {
        assert.throws(
            () => new Microphone('Mic 33', { [BACKEND]: backend }),
            (error: unknown) =>
                error instanceof PattieError &&
                error.code === 'TOO_MANY_DEVICES' &&
                error.message.includes('at most 32 at a time'),
        );
    } finally {
        for (const mic of mics) {
            mic.close();
        }
    }
});

/** What an app does with a code: a switch the compiler checks covers every one. */
function fixFor(code: PattieErrorCode): string {
    switch (code) {
        case 'DRIVER_NOT_INSTALLED':
        case 'DRIVER_REMOVED':
        case 'VERSION_MISMATCH':
            return 'reinstall';
        case 'DUPLICATE_NAME':
        case 'TOO_MANY_DEVICES':
            return 'close another';
        case 'AUDIO_SERVER_UNAVAILABLE':
        case 'ACCESS_DENIED':
        case 'NO_BACKEND':
        case 'UNSUPPORTED_FORMAT':
        case 'BAD_BUFFER_SIZE':
        case 'BAD_NAME':
        case 'WRONG_KIND':
        case 'ALREADY_TAKEN':
        case 'SYSTEM_REFUSED':
        case 'PROTOCOL_ERROR':
        case 'OS_ERROR':
        case 'AUDIO_LOST':
        case 'CLOSED':
        case 'ERROR':
        case 'UNSUPPORTED_PLATFORM':
            return 'other';
        default: {
            const unknown: never = code;
            return unknown;
        }
    }
}

test('an error code is one of PattieErrorCode, and the native error is its cause', () => {
    const backend = new FakeBackend();
    using _mic = new Microphone('Agent Mic', { [BACKEND]: backend });

    let caught: unknown;
    try {
        new Microphone('Agent Mic', { [BACKEND]: backend });
    } catch (error) {
        caught = error;
    }

    assert.ok(caught instanceof PattieError);
    assert.equal(fixFor(caught.code), 'close another');
    assert.ok(caught.cause instanceof Error);
    assert.match(caught.cause.message, /^DUPLICATE_NAME: /);
});

test('an argument of the wrong type is a TypeError that names it', () => {
    const backend = new FakeBackend();
    const make = (name: unknown, options: object) => () =>
        new Microphone(name as string, { ...options, [BACKEND]: backend });
    const wrong: [() => unknown, RegExp][] = [
        [make(undefined, {}), /^name must be a string, not undefined$/],
        [make('Agent Mic', { rate: '48000' }), /^rate must be a number, not string$/],
        [
            make('Agent Mic', { channels: null, strict: 1 }),
            /^strict must be a boolean, not number$/,
        ],
        [make('Agent Mic', { format: 'pcm16' }), /^a format is \{ rate, encoding, channels \}/],
        [make('Agent Mic', { format: { encoding: 'pcm16' } }), /^format\.rate must be a number/],
        [make('Agent Mic', { format: { rate: 24_000 } }), /^encoding must be 'f32', 'pcm16' or/],
    ];
    for (const [call, message] of wrong) assert.throws(call, { name: 'TypeError', message });
});

test("a rate or a channel count that isn't a whole number is UNSUPPORTED_FORMAT, not cut to fit", () => {
    const backend = new FakeBackend();
    const formats = [{ rate: 48_000.7 }, { rate: 2 ** 32 + 48_000 }, { channels: 65_537 }];
    for (const options of formats) {
        assert.throws(
            () => new Microphone('Agent Mic', { ...options, [BACKEND]: backend }),
            (error: unknown) => error instanceof PattieError && error.code === 'UNSUPPORTED_FORMAT',
        );
    }
});
