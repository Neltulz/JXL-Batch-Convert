import { afterEach, expect, it } from 'vitest';
import OutputSettings from '../../src/renderer/src/components/OutputSettings.svelte';
import { AppController } from '../../src/renderer/src/lib/controller.svelte';
import { defaultSettings } from '../../src/shared/settings';
import { cleanup, render } from './helpers';

afterEach(cleanup);

it.each(['overwrite', 'rename-old'] as const)('enables %s in the existing output control', (action) => {
  const model = new AppController();
  model.ready = true;
  model.settings = { ...defaultSettings(), existingAction: action };
  const root = render(OutputSettings, { model });
  const option = root.querySelector<HTMLOptionElement>(`option[value="${action}"]`)!;
  expect(option.disabled).toBe(false);
  expect(option.textContent?.trim()).toBe(action === 'overwrite' ? 'Overwrite' : 'Rename old');
  expect(Boolean(root.querySelector('.overwrite-warning'))).toBe(action === 'overwrite');
});
