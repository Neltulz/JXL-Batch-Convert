import { afterEach, expect, it, vi } from 'vitest';
import { flushSync } from 'svelte';
import ConverterWorkspace from '../../src/renderer/src/components/workspace/ConverterWorkspace.svelte';
import { AppController } from '../../src/renderer/src/lib/controller.svelte';
import { applyPreset } from '../../src/shared/settings';
import { cleanup, render } from './helpers';

afterEach(async () => {
  await cleanup();
  vi.unstubAllGlobals();
});

it.each(['default', 'near-lossless'] as const)('mounts quality controls after loading the %s preset', (preset) => {
  vi.stubGlobal(
    'ResizeObserver',
    class {
      observe() {}
      disconnect() {}
    }
  );
  const model = new AppController();
  const root = render(ConverterWorkspace, { model });
  expect(root.querySelector('#encoding-settings-quality-panel')).toBeNull();
  flushSync(() => {
    model.settings = applyPreset(model.settings, preset);
    model.ready = true;
  });
  const panel = root.querySelector<HTMLElement>('#encoding-settings-quality-panel')!;
  expect(panel).not.toBeNull();
  const headings = [...panel.querySelectorAll('h3')].map((heading) => heading.textContent);
  expect(headings).toEqual(expect.arrayContaining(['Image settings', 'Quality', 'Encoding effort']));
  expect(headings).toContain('Lossless comparison');
  const comparison = [...panel.querySelectorAll('h3')].find((heading) => heading.textContent === 'Lossless comparison')!.closest('section')!;
  expect(comparison.querySelector<HTMLInputElement>('input[type="checkbox"]')?.disabled).toBe(false);
  expect(comparison.querySelector<HTMLInputElement>('input[type="checkbox"]')?.checked).toBe(false);
  expect(panel.querySelector('[aria-label="Quality shortcuts"]')).not.toBeNull();
  expect(panel.querySelector('[aria-label="Effort slider"]')).not.toBeNull();
});
