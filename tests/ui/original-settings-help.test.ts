import { afterEach, expect, it } from 'vitest';
import { flushSync } from 'svelte';
import OriginalSettings from '../../src/renderer/src/components/OriginalSettings.svelte';
import { AppController } from '../../src/renderer/src/lib/controller.svelte';
import { hideTooltip } from '../../src/renderer/src/components/ui/overlays/no-lag-tooltip';
import { cleanup, installPopoverStub, render } from './helpers';

afterEach(async () => {
  hideTooltip(undefined, true);
  await cleanup();
});

it('provides contextual, keyboard-accessible explanations for original handling', () => {
  const restorePopover = installPopoverStub();
  const model = new AppController();
  model.settings.protectedOriginalAction = 'archive';
  const root = render(OriginalSettings, { model });
  expect(root.textContent).not.toContain('Recycle Bin first moves');
  for (const [label, detail] of [
    ['About After successful conversion', 'Permanent deletion cannot be undone'],
    ['About Protected originals', 'matching source and output identities'],
    ['About archive preview', '1600 pixels']
  ]) {
    hideTooltip(undefined, true);
    flushSync(() => root.querySelector<HTMLElement>(`[aria-label="${label}"]`)!.focus());
    expect(document.querySelector('.no-lag-tooltip-body')?.textContent).toContain(detail);
  }
  hideTooltip(undefined, true);
  restorePopover();
});
