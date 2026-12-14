import { describe, expect, it } from 'vitest';
import { mkdtemp, writeFile } from 'node:fs/promises';
import { join } from 'node:path';
import { tmpdir } from 'node:os';
import { removeTestDirectory } from './helpers/temp';
import { balancedEncoderThreads, recommendedJobCount } from '../src/shared/cpu-recommendations';
import { defaultSettings } from '../src/shared/settings';
import { settingsSchema } from '../src/shared/settings-schema';
import { SettingsStore } from '../src/main/settings/store';

describe('CPU recommendations', () => {
  it('scales recommended concurrent jobs with available logical threads', () => {
    expect([1, 2, 4, 8, 16, 64].map(recommendedJobCount)).toEqual([1, 1, 2, 4, 8, 8]);
    expect(balancedEncoderThreads(16, 8)).toBe(2);
    expect(balancedEncoderThreads(16, 4)).toBe(4);
    expect(balancedEncoderThreads(256, 1)).toBe(64);
  });
  it('uses the recommended job count for a new settings store', () => {
    const store = new SettingsStore('unused.json', 'cjxl.exe', 8);
    expect(store.get()).toMatchObject({ maxJobs: 8, encoderThreads: 'auto' });
  });
  it('preserves saved job counts while migrating old thread settings', async () => {
    const dir = await mkdtemp(join(tmpdir(), 'jxl-cpu-settings-'));
    try {
      const file = join(dir, 'settings.json');
      const { encoderThreads: _old, ...saved } = { ...defaultSettings(), maxJobs: 3 };
      await writeFile(file, JSON.stringify(saved));
      const store = new SettingsStore(file, '', 8);
      await store.load();
      expect(store.get()).toMatchObject({ maxJobs: 3, encoderThreads: 'auto' });
    } finally {
      await removeTestDirectory(dir);
    }
  });
  it('migrates older settings and validates manual encoder threads', () => {
    const { encoderThreads: _old, ...old } = defaultSettings();
    expect(settingsSchema.parse(old).encoderThreads).toBe('auto');
    for (const value of ['auto', 0, 1, 2, 64])
      expect(settingsSchema.parse({ ...old, encoderThreads: value }).encoderThreads).toBe(value);
    for (const value of [-1, 1.5, 65, '2', null])
      expect(settingsSchema.safeParse({ ...old, encoderThreads: value }).success).toBe(false);
  });
});
