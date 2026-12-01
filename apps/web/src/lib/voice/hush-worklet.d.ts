/** Types for the plain-JS worklet module, which is also imported by tests. */
export const HOST_RATE: number;
export const MODEL_RATE: number;
export const RATIO: number;
export const HOP: number;
export const PREFILL: number;

export function designLowpass(
  taps?: number,
  cutoffHz?: number,
  sampleRate?: number,
  beta?: number,
): Float32Array;

export class Decimator {
  constructor(taps?: Float32Array);
  process(input: Float32Array, count: number, out: Float32Array): number;
}

export class Interpolator {
  constructor(taps?: Float32Array);
  process(input: Float32Array, count: number, out: Float32Array): number;
}

export class HushChain {
  constructor(enhance: (input: Float32Array, output: Float32Array) => boolean);
  underruns: number;
  failed: boolean;
  process(input: Float32Array, count: number, output: Float32Array): void;
}
