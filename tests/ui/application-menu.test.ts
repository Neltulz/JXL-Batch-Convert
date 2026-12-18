import { afterEach, expect, it, vi } from 'vitest';
import { flushSync } from 'svelte';
import ApplicationMenu from '../../src/renderer/src/components/ApplicationMenu.svelte';
import { AppController } from '../../src/renderer/src/lib/controller.svelte';
import { cleanup, render } from './helpers';

afterEach(cleanup);

it('groups advanced file actions in an icon-labelled submenu and invokes them', () => {
  const model = new AppController();
  const reset = vi.spyOn(model, 'resetSettings').mockResolvedValue(undefined);
  const root = render(ApplicationMenu, { model });
  const button = (label: string) => [...root.querySelectorAll<HTMLButtonElement>('button')].find((entry) => entry.textContent?.trim() === label)!;
  flushSync(() => button('File').click());
  expect(button('Settings…')).toBeTruthy();
  expect(button('Reset settings')).toBeUndefined();
  expect(button('Advanced').querySelector('svg')).toBeTruthy();
  flushSync(() => button('Advanced').click());
  expect(button('Select cjxl.exe…').querySelector('svg')).toBeTruthy();
  expect(button('Open user data folder')).toBeTruthy();
  flushSync(() => button('Reset settings').click());
  expect(reset).toHaveBeenCalledOnce();
  expect(root.querySelector('[role="menu"]')).toBeNull();
});
