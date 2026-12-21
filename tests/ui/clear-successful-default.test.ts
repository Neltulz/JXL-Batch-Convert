import { afterEach, expect, it } from 'vitest';
import { readClearSuccessful, saveClearSuccessful } from '../../src/renderer/src/lib/preferences/clear-successful';

afterEach(() => localStorage.removeItem('jxl.clearSuccessfulFromQueue'));

it('defaults to removing converted queue entries and preserves the saved choice', () => {
  localStorage.removeItem('jxl.clearSuccessfulFromQueue');
  expect(readClearSuccessful()).toBe(true);
  saveClearSuccessful(false);
  expect(readClearSuccessful()).toBe(false);
  saveClearSuccessful(true);
  expect(readClearSuccessful()).toBe(true);
});
