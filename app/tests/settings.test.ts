import { settingsSchema } from '../src/shared/settings-schema';
import { removeTestDirectory } from './helpers/temp';
import { describe, expect, it } from 'vitest';
import { mkdtemp, readFile, rm, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { defaultSettings, applyPreset } from '../src/shared/settings';
import { SettingsStore } from '../src/main/settings/store';
import { importLegacySettings } from '../src/main/settings/legacy';

describe('settings', () => {
  it('rejects invalid worker counts, unknown keys, and paths masquerading as subfolder names', () => {
    for (const patch of [
      { maxJobs: 0 },
      { maxJobs: 33 },
      { distance: NaN },
      { subfolder: '..' },
      { subfolder: 'x/y' },
      { subfolder: 'NUL' },
      { unexpected: true }
    ]) {
      expect(settingsSchema.safeParse({ ...defaultSettings(), ...patch }).success).toBe(false);
    }
    expect(settingsSchema.parse({ ...defaultSettings(), effort: 10 }).effort).toBe(10);
  });
  it('loads old settings with a default queue height and validates saved heights', () => {
    const { fileQueueHeight: _oldHeight, fileQueueWidth: _oldWidth, ...legacy } = defaultSettings();
    expect(settingsSchema.parse(legacy).fileQueueHeight).toBe(220);
    expect(settingsSchema.parse(legacy).fileQueueWidth).toBe(360);
    expect(settingsSchema.safeParse({ ...legacy, fileQueueHeight: 20 }).success).toBe(false);
    expect(settingsSchema.safeParse({ ...legacy, fileQueueHeight: 20000 }).success).toBe(false);
  });
  it('makes lossless presets use distance zero and modular mode', () => {
    const settings = applyPreset(defaultSettings(), 'lossless');
    expect(settings).toMatchObject({ distance: 0, mathMode: 'modular', noise: false });
  });
  it('imports old NW.js settings without losing output or quality preferences', () => {
    expect(
      importLegacySettings(
        {
          jxl_distance: '0.1',
          jxl_effort: 7,
          theme: 'Light',
          outputMode: 'Specific',
          specificPath: 'E:\\Images',
          fileExistsAction: 'Rename New'
        },
        'cjxl.exe'
      )
    ).toMatchObject({
      distance: 0.1,
      effort: 7,
      theme: 'light',
      outputMode: 'specific',
      outputDir: 'E:\\Images',
      existingAction: 'rename-new'
    });
  });
  it('serializes concurrent writes and preserves a corrupt settings file on load', async () => {
    const directory = await mkdtemp(join(tmpdir(), 'jxl-settings-test-'));
    try {
      const file = join(directory, 'settings.json');
      await writeFile(file, 'broken original');
      const store = new SettingsStore(file, 'encoder.exe');
      await store.load();
      expect(store.warning).toBeTruthy();
      expect(await readFile(file, 'utf8')).toBe('broken original');
      await Promise.all([
        store.save({ ...store.get(), effort: 2 }),
        store.save({ ...store.get(), effort: 8 })
      ]);
      expect(JSON.parse(await readFile(file, 'utf8')).effort).toBe(8);
      expect(store.get().effort).toBe(8);
    } finally {
      await removeTestDirectory(directory);
    }
  });
});
