// Arguments of the wrong type, as a TypeError that names the argument: napi-rs's
// own errors aren't TypeErrors, and speak of Rust types.

/** Throws unless `value` is a `type`; `what` is the argument's name. */
export function checkType(
    what: string,
    value: unknown,
    type: 'string' | 'number' | 'boolean',
): void {
    if (typeof value === type) return;
    throw new TypeError(`${what} must be a ${type}, not ${value === null ? 'null' : typeof value}`);
}

/** The most channels the native module's integer holds; a rate has 32 bits. */
export const MAX_CHANNELS = 0xffff;

/**
 * `value` as the native module takes it. One its integer can't hold is 0, which
 * is UNSUPPORTED_FORMAT: napi would cut 48,000.7 to 48,000 and take it.
 */
export function whole(what: string, value: number, max = 0xffff_ffff): number {
    checkType(what, value, 'number');
    return Number.isInteger(value) && value >= 0 && value <= max ? value : 0;
}
