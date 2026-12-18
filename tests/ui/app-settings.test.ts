import { afterEach, expect, it, vi } from 'vitest';
import { flushSync } from 'svelte';
import AppSettingsDialog from '../../src/renderer/src/components/AppSettingsDialog.svelte';
import { AppController } from '../../src/renderer/src/lib/controller.svelte';
import { cleanup, render } from './helpers';

afterEach(cleanup);

it('offers accessible appearance choices and saves changes immediately', () => {
  const model = new AppController();
  const update = vi.spyOn(model, 'updateSettings').mockImplementation((settings) => { model.settings = settings; });
  const root = render(AppSettingsDialog, { model, onclose: vi.fn() });
  expect(root.querySelector('dialog[open]')).toBeTruthy();
  const radio = (value: string) => root.querySelector<HTMLInputElement>(`input[type="radio"][value="${value}"]`)!;
  expect(radio('comfortable').checked).toBe(true);
  flushSync(() => radio('compact').click());
  expect(update).toHaveBeenLastCalledWith(expect.objectContaining({ density: 'compact' }));
  expect(model.settings.density).toBe('compact');
  flushSync(() => radio('light').click());
  expect(update).toHaveBeenLastCalledWith(expect.objectContaining({ theme: 'light', density: 'compact' }));
  expect(radio('compact').checked).toBe(true);
});


it('sets zoom, text size, and reduced motion through their respective settings', () => {
  const model = new AppController();
  const update = vi.spyOn(model, 'updateSettings').mockImplementation((settings) => { model.settings = settings; });
  const root = render(AppSettingsDialog, { model, onclose: vi.fn() });
  const slider = (label: string) => root.querySelector<HTMLInputElement>(`input[aria-label="${label} slider"]`)!;
  const change = (input: HTMLInputElement, value: number) => flushSync(() => {
    input.value = String(value);
    input.dispatchEvent(new Event('input', { bubbles: true }));
    input.dispatchEvent(new Event('change', { bubbles: true }));
  });
  change(slider('App zoom (%)'), 125);
  expect(model.settings.zoomPercent).toBe(125);
  change(slider('Text size (%)'), 120);
  expect(model.settings.fontScalePercent).toBe(120);
  const reduce = root.querySelector<HTMLButtonElement>('[role="switch"][aria-label="Reduce motion"]')!;
  expect(reduce).toBeTruthy();
  flushSync(() => reduce.click());
  expect(update).toHaveBeenLastCalledWith(expect.objectContaining({ reduceMotion: true, fontScalePercent: 120, zoomPercent: 125 }));
});
