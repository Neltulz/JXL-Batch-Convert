import { beforeEach, expect, it, vi } from 'vitest';
import { writeFile } from 'node:fs/promises';
import { hdrPng } from './helpers/png';
import { prepareAvif } from '../src/main/conversion/avif';

const input = vi.hoisted(() => ({
  frames: 1,
  gainMap: 'Absent',
  transfer: 16,
  primaries: 9,
  depth: 10
}));
vi.mock('../src/main/conversion/encoder', async () => ({
  runTool: async (_exe: string, args: string[]) => {
    await writeFile(args.at(-1)!, hdrPng(input.transfer));
    return {
      stderr: '',
      stdout: `Bit Depth: ${input.depth}\nColor Primaries: ${input.primaries}\nTransfer Char. : ${input.transfer}\nGain map : ${input.gainMap}\n${input.frames} frames`
    };
  }
}));
beforeEach(() => {
  Object.assign(input, { frames: 1, gainMap: 'Absent', transfer: 16, primaries: 9, depth: 10 });
});
const prepare = () =>
  prepareAvif(
    'input.avif',
    { decoder: 'avifdec', inspector: 'jxlinfo' },
    1,
    new AbortController().signal
  );
it('rejects animation instead of silently taking the first frame', async () => {
  input.frames = 2;
  await expect(prepare()).rejects.toThrow('animated AVIF');
});
it('rejects gain-map AVIF instead of silently losing alternate HDR content', async () => {
  input.gainMap = 'Present';
  await expect(prepare()).rejects.toThrow('gain maps');
});
it('rejects unspecified transfer functions instead of guessing SDR', async () => {
  input.transfer = 2;
  await expect(prepare()).rejects.toThrow('unspecified');
});
it('rejects metadata mismatches introduced during decoding', async () => {
  input.primaries = 1;
  await expect(prepare()).rejects.toThrow('metadata changed');
});
