import { afterEach, expect, it, vi } from 'vitest';
import { flushSync } from 'svelte';
import ConverterWorkspace from '../../src/renderer/src/components/workspace/ConverterWorkspace.svelte';
import { AppController } from '../../src/renderer/src/lib/controller.svelte';
import { cleanup, render } from './helpers';

afterEach(async () => {
  await cleanup();
  vi.unstubAllGlobals();
});

it('mounts all quality controls after settings finish loading', () => {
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
    model.ready = true;
  });
  const panel = root.querySelector<HTMLElement>('#encoding-settings-quality-panel')!;
  expect(panel).not.toBeNull();
  expect(panel.querySelectorAll('.settings-group')).toHaveLength(4);
  expect(panel.querySelector('[aria-label="Quality shortcuts"]')).not.toBeNull();
  expect(panel.querySelector('[aria-label="Effort slider"]')).not.toBeNull();
  expect(panel.querySelectorAll('.settings-row')).toHaveLength(5);
});
