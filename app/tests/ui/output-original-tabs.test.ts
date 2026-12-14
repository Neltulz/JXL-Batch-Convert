import { afterEach, expect, it, vi } from 'vitest';
import { flushSync } from 'svelte';
import OriginalSettings from '../../src/renderer/src/components/OriginalSettings.svelte';
import OutputSettings from '../../src/renderer/src/components/OutputSettings.svelte';
import { AppController } from '../../src/renderer/src/lib/controller.svelte';
import { cleanup, render } from './helpers';

afterEach(cleanup);

it('keeps moved filename controls editable and explains when they apply', () => {
  const model = new AppController();
  model.settings = {
    ...model.settings,
    originalAction: 'keep',
    protectOriginals: false,
    originalPrefix: 'old-'
  };
  const update = vi.spyOn(model, 'updateSettings').mockImplementation(() => {});
  const root = render(OriginalSettings, { model, section: 'moved-original-filenames' });
  expect(root.textContent).toContain('apply when originals or protected originals are moved');
  expect(root.textContent).not.toContain('After successful conversion');
  const label = [...root.querySelectorAll('label')].find(
    (node) => node.textContent === 'Moved original prefix'
  )!;
  const prefix = root.querySelector<HTMLInputElement>(`input[id="${label.htmlFor}"]`)!;
  expect(prefix.value).toBe('old-');
  flushSync(() => {
    prefix.value = 'new-';
    prefix.dispatchEvent(new Event('change', { bubbles: true }));
  });
  expect(update).toHaveBeenCalledWith(expect.objectContaining({ originalPrefix: 'new-' }));
});

it('shows only the selected original settings group', () => {
  const model = new AppController();
  const root = render(OriginalSettings, { model, section: 'protected-originals' });
  expect(root.textContent).toContain('Protect originals with content');
  expect(root.textContent).not.toContain('After successful conversion');
  expect(root.textContent).not.toContain('Moved original prefix');
});

it('switches output sections by keyboard while settings are disabled', () => {
  const model = new AppController();
  model.settings = { ...model.settings, originalAction: 'keep', protectOriginals: false };
  const root = render(OutputSettings, { model });
  const tabs = [...root.querySelectorAll<HTMLButtonElement>('[role="tab"]')];
  expect(tabs.map((tab) => tab.textContent?.trim())).toEqual([
    'Output filenames',
    'Output folder',
    'Original handling',
    'Protected originals',
    'Moved original filenames'
  ]);
  expect(root.querySelector('fieldset:disabled')).not.toBeNull();
  flushSync(() =>
    tabs[0].dispatchEvent(new KeyboardEvent('keydown', { key: 'End', bubbles: true }))
  );
  expect(tabs[4].getAttribute('aria-selected')).toBe('true');
  expect(document.activeElement).toBe(tabs[4]);
  const panel = root.querySelector<HTMLElement>('#output-settings-moved-original-filenames-panel')!;
  expect(panel.hidden).toBe(false);
  expect(panel.getAttribute('aria-labelledby')).toBe(tabs[4].id);
  expect(tabs[4].getAttribute('aria-controls')).toBe(panel.id);
  expect(root.textContent).toContain('apply when originals or protected originals are moved');
  expect(root.querySelector('fieldset:disabled')).not.toBeNull();
});
