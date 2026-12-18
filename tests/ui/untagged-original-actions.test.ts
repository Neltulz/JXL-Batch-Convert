import { expect, it } from 'vitest';
import { defaultSettings } from '../../src/shared/settings';
import { settingsSchema } from '../../src/shared/settings-schema';
import { resetOutputPage } from '../../src/shared/output-settings';
import { summarizeBatch } from '../../src/renderer/src/lib/batch-preflight';

it('requires a separate opt-in for actions on untagged images, including after migration and reset', () => {
  const { allowAssumedSrgbOriginalActions, ...legacy } = defaultSettings();
  expect(legacy.assumeUntaggedSrgb).toBe(true);
  expect(allowAssumedSrgbOriginalActions).toBe(false);
  expect(settingsSchema.parse(legacy).allowAssumedSrgbOriginalActions).toBe(false);
  expect(settingsSchema.safeParse({ ...legacy, allowAssumedSrgbOriginalActions: 'true' }).success).toBe(false);
  const enabled = { ...legacy, allowAssumedSrgbOriginalActions: true };
  expect(settingsSchema.parse(enabled).allowAssumedSrgbOriginalActions).toBe(true);
  expect(resetOutputPage(enabled, 'original-handling').allowAssumedSrgbOriginalActions).toBe(false);
});

it.each([[false, false], [true, false], [false, true], [true, true]])(
  'describes the effective untagged color policy for conversion=%s and actions=%s',
  (assumeUntaggedSrgb, allowAssumedSrgbOriginalActions) => {
    const settings = { ...defaultSettings(), originalAction: 'delete' as const, assumeUntaggedSrgb, allowAssumedSrgbOriginalActions };
    const summary = summarizeBatch([], settings, {
      statuses: {}, results: {}, recovered: new Set(), inspected: new WeakMap(),
      registryState: 'fresh', encoderExists: true, capabilities: null
    }).originals.join(' ');
    expect(summary).toContain('Permanently delete eligible originals');
    expect(summary).toContain(assumeUntaggedSrgb && allowAssumedSrgbOriginalActions
      ? 'original color space is assumed to be sRGB'
      : 'stay protected');
  }
);
