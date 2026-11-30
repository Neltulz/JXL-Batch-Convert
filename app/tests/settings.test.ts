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
  it('defaults older settings to automatic depth and rejects unsupported output depths', () => {
    const { outputBitDepth: _depth, ...old } = defaultSettings();
    expect(settingsSchema.parse(old).outputBitDepth).toBe('auto');
    for (const outputBitDepth of ['auto', 8, 10, 12, 16])
      expect(settingsSchema.parse({ ...old, outputBitDepth }).outputBitDepth).toBe(outputBitDepth);
    for (const outputBitDepth of [0, 9, 32, '10', null])
      expect(settingsSchema.safeParse({ ...old, outputBitDepth }).success).toBe(false);
    expect(
      applyPreset({ ...defaultSettings(), outputBitDepth: 10 }, 'lossless').outputBitDepth
    ).toBe(10);
  });
  it('uses the generic d1/e7 preset by default and on reset', async () => {
    const settings = defaultSettings('encoder.exe');
    expect(settings).toMatchObject({
      preset: 'default',
      distance: 1,
      effort: 7,
      mathMode: 'vardct'
    });
    expect(applyPreset(settings, 'default')).toEqual(settings);
    const directory = await mkdtemp(join(tmpdir(), 'jxl-defaults-test-'));
    try {
      const store = new SettingsStore(join(directory, 'settings.json'), 'encoder.exe');
      await store.save(applyPreset(settings, 'lossless'));
      expect(await store.reset()).toEqual(settings);
    } finally {
      await removeTestDirectory(directory);
    }
  });
  it.each([
    {
      preset: 'hdr-lossless',
      distance: 0,
      mathMode: 'modular',
      forceVardct: false,
      expected: 'lossless'
    },
    {
      preset: 'hdr-balanced',
      distance: 0.5,
      mathMode: 'vardct',
      forceVardct: true,
      expected: 'custom'
    },
    {
      preset: 'hdr-lossless',
      distance: 0.2,
      mathMode: 'modular',
      forceVardct: false,
      expected: 'custom'
    }
  ])(
    'migrates saved/imported $preset at d$distance without changing quality',
    async ({ expected, ...patch }) => {
      const original = {
        ...defaultSettings('encoder.exe'),
        ...patch,
        theme: 'light',
        outputDir: 'E:\\Images',
        maxJobs: 3
      };
      const migrated = { ...original, preset: expected };
      expect(importLegacySettings(original, 'other.exe')).toEqual(migrated);
      const directory = await mkdtemp(join(tmpdir(), 'jxl-migration-test-'));
      try {
        const file = join(directory, 'settings.json');
        await writeFile(file, JSON.stringify(original));
        const store = new SettingsStore(file, 'other.exe');
        await store.load();
        expect(store.get()).toEqual(migrated);
        expect(store.warning).toBeUndefined();
        expect(JSON.parse(await readFile(file, 'utf8'))).toEqual(original);
      } finally {
        await removeTestDirectory(directory);
      }
    }
  );
  it('rejects invalid modern imports instead of treating them as NW.js settings', () => {
    expect(() => importLegacySettings({ ...defaultSettings(), preset: 'unknown' }, '')).toThrow();
    expect(() => importLegacySettings({ ...defaultSettings(), distance: -1 }, '')).toThrow();
  });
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
