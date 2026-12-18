import { afterEach, expect, it } from 'vitest';
import OriginalSettings from '../../src/renderer/src/components/OriginalSettings.svelte';
import RecoveryPanel from '../../src/renderer/src/components/files/RecoveryPanel.svelte';
import { AppController } from '../../src/renderer/src/lib/controller.svelte';
import { cleanup, render } from './helpers';

afterEach(cleanup);

it('offers recycle and protected moves and explains the restore location', () => {
  const model = new AppController();
  model.ready = true;
  model.settings.originalAction = 'recycle';
  model.settings.protectedOriginalAction = 'move';
  const root = render(OriginalSettings, { model });
  expect(root.querySelector<HTMLOptionElement>('option[value="recycle"]')?.disabled).toBe(false);
  const moves = root.querySelectorAll<HTMLOptionElement>('option[value="move"]');
  expect(moves.length).toBe(2);
  expect([...moves].every((option) => !option.disabled)).toBe(true);
  expect(root.textContent).toContain('.jxl-recycle-');
});

it('shows recycle records in the active recovery panel even without a saved queue', () => {
  const model = new AppController();
  model.recycleReviews = [{
    id: 'test', disposition: 'staged-needs-review', sourcePath: 'source.jpg',
    stagingPath: 'staging/source.jpg', outputPath: null, issues: []
  }];
  const root = render(RecoveryPanel, { model });
  expect(root.textContent).toContain('Recycle staging records (1)');
  expect(root.textContent).not.toContain('No previous batches');
});
