import { expect, it } from 'vitest';
import { needsToneMapping } from '../src/main/previews/color-metadata';
import { tagHdrPng } from '../src/main/previews/png-color';
import { solidColorPng } from './helpers/png';
it('distinguishes HDR signaling from source precision', () => {
  for (const depth of [8, 10, 12, 16]) {
    expect(needsToneMapping({ depth, transfer: 13, hasIcc: false })).toBe(false);
    expect(needsToneMapping({ depth, transfer: 16, hasIcc: false })).toBe(true);
    expect(needsToneMapping({ depth, transfer: 18, hasIcc: false })).toBe(true);
  }
  expect(needsToneMapping({ depth: 16, hasIcc: true })).toBe(false);
});
it('retags the reduced preview with original HDR CICP and removes conflicting SDR tags', () => {
  const png = tagHdrPng(solidColorPng(13, [0.5, 0.5, 0.5]), 9, 16);
  expect(png.toString('ascii', 37, 41)).toBe('cICP');
  expect([...png.subarray(41, 45)]).toEqual([9, 16, 0, 1]);
  expect(() => tagHdrPng(solidColorPng(13, [0.5, 0.5, 0.5], 8), 9, 16)).toThrow('16-bit');
});
