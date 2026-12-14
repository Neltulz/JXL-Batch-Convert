import { afterEach, expect, it, vi } from 'vitest';
import { flushSync } from 'svelte';
import SettingsTabs from '../../src/renderer/src/components/ui/layout/SettingsTabs.svelte';
import { cleanup, keyboard, render } from './helpers';

afterEach(async () => {
  await cleanup();
  vi.unstubAllGlobals();
});

it('selects tabs with mouse and keyboard and keeps only the selected tab in the tab order', () => {
  const root = render(SettingsTabs, {
    label: 'Settings',
    idPrefix: 'main-settings',
    value: 'encoding',
    tabs: [
      { id: 'encoding', label: 'Encoding' },
      { id: 'output', label: 'Output' }
    ]
  });
  const [encoding, output] = root.querySelectorAll<HTMLButtonElement>('[role="tab"]');
  expect(encoding.getAttribute('aria-selected')).toBe('true');
  expect(encoding.getAttribute('aria-controls')).toBe('main-settings-encoding-panel');
  expect(output.tabIndex).toBe(-1);
  flushSync(() => keyboard(encoding, 'ArrowRight'));
  expect(output.getAttribute('aria-selected')).toBe('true');
  expect(output.tabIndex).toBe(0);
  expect(document.activeElement).toBe(output);
  flushSync(() => keyboard(output, 'Home'));
  expect(encoding.getAttribute('aria-selected')).toBe('true');
});

it('reports the orientation that matches the available container width', () => {
  let resize: (entries: { contentRect: { width: number } }[]) => void = () => {};
  vi.stubGlobal(
    'ResizeObserver',
    class {
      constructor(callback: typeof resize) {
        resize = callback;
      }
      observe() {}
      disconnect() {}
    }
  );
  const root = render(SettingsTabs, {
    label: 'Sections',
    orientation: 'vertical',
    value: 'a',
    tabs: [
      { id: 'a', label: 'A' },
      { id: 'b', label: 'B' }
    ]
  });
  const list = root.querySelector('[role="tablist"]')!;
  flushSync(() => resize([{ contentRect: { width: 700 } }]));
  expect(list.getAttribute('aria-orientation')).toBe('horizontal');
  flushSync(() => resize([{ contentRect: { width: 900 } }]));
  expect(list.getAttribute('aria-orientation')).toBe('vertical');
});
