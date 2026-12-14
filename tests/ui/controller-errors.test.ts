import { expect, it } from 'vitest';
import { AppController } from '../../src/renderer/src/lib/controller.svelte';

it('displays actionable string errors returned by Tauri commands', async () => {
  const model = new AppController();
  await model.perform(async () => { throw 'Settings backup retained for review.'; });
  expect(model.error).toBe('Settings backup retained for review.');
  await model.perform(async () => { throw ' '; });
  expect(model.error).toBe('Operation failed.');
});
