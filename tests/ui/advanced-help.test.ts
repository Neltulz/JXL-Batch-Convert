import { afterEach, expect, it, vi } from 'vitest';
import { flushSync } from 'svelte';
import EncodingSettings from '../../src/renderer/src/components/EncodingSettings.svelte';
import { AppController } from '../../src/renderer/src/lib/controller.svelte';
import type { Settings } from '../../src/shared/types';
import { hideTooltip } from '../../src/renderer/src/components/ui/overlays/no-lag-tooltip';
import { cleanup, installPopoverStub, render } from './helpers';

afterEach(async () => {
  hideTooltip(undefined, true);
  await cleanup();
  vi.restoreAllMocks();
});

it('provides accessible, structured recommendations for advanced controls', () => {
  const restorePopover = installPopoverStub();
  const settings = new AppController().settings;
  const root = render(EncodingSettings, {
    settings,
    disabled: false,
    onchange: (next: Settings) => Object.assign(settings, next)
  });
  const section = [...root.querySelectorAll<HTMLElement>('[role="tab"]')].find((node) =>
    node.textContent?.includes('Advanced Encoding')
  )!;
  flushSync(() => section.click());
  for (const label of [
    'About encoding mode',
    'About untagged EXR color',
    'About JPEG handling',
    'About progressive rendering',
    'About Faster decoding (0–4)',
    'About Alpha distance (0–25)',
    'About Encoder input buffering',
    'About colors under transparency',
    'About photon noise synthesis'
  ]) {
    expect(root.querySelector(`[aria-label="${label}"]`)).not.toBeNull();
  }
  const info = root.querySelector<HTMLElement>('[aria-label="About untagged EXR color"]')!;
  flushSync(() => info.focus());
  const tooltip = document.querySelector('[role="tooltip"]')!;
  expect(tooltip.querySelector('.no-lag-tooltip-heading')?.textContent).toBe('Untagged EXR color');
  expect(tooltip.querySelector('.no-lag-tooltip-footer')?.textContent).toContain('off unless');
  hideTooltip(undefined, true);
  restorePopover();
});
