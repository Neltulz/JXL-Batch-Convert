import { afterEach, expect, it } from 'vitest';
import BatchPreflightDialog from '../../src/renderer/src/components/BatchPreflightDialog.svelte';
import { AppController } from '../../src/renderer/src/lib/controller.svelte';
import { cleanup, installPopoverStub, render } from './helpers';

afterEach(cleanup);

it('separates blocking issues and keeps full file details available by keyboard', () => {
  const restorePopover = installPopoverStub();
  try {
    const model = new AppController();
    model.preflight = {
      failedOnly: false, signature: 'test', ready: 1, uninspected: 0, review: 1, unsupported: 1, excluded: 0,
      originalAction: 'delete', outputOverwrite: true,
      originals: ['Permanently delete eligible originals.'], originalDetails: ['Only verified files qualify.'],
      output: 'Input folder. Overwrite existing outputs.', blockers: ['Resolve conflicts before continuing.'],
      issues: [
        { category: 'Unsupported', blocking: true, path: 'C:\\folder\\conflict.png', reason: 'Duplicate output.' },
        { category: 'Needs review', path: 'C:\\folder\\photo.png', reason: 'Could not read file details. Image details unavailable' }
      ]
    };
    const root = render(BatchPreflightDialog, { model });
    expect(root.querySelector('.counts .positive')?.textContent).toContain('1');
    expect(root.querySelector('.counts .caution')?.textContent).toContain('Needs review');
    expect(root.querySelector('.counts .danger')?.textContent).toContain('Unsupported');
    expect(root.querySelector('[role="alert"]')?.textContent).toContain('Resolve conflicts');
    expect(root.querySelector('.policy-row .danger')?.textContent).toContain('Permanently delete');
    expect(root.querySelectorAll('.policy-row .danger')[1]?.textContent).toContain('Overwrite');
    expect(root.querySelector('details summary')?.textContent).toContain('Eligibility');
    expect(root.textContent).toContain('Batch conflict');
    expect(root.textContent).toContain('Image details unavailable.');
    const info = root.querySelector<HTMLElement>('[aria-label="Details for conflict.png"]')!;
    info.focus();
    expect(document.querySelector('[role="tooltip"]')?.textContent).toContain('C:\\folder\\conflict.png');
    expect(document.querySelector('[role="tooltip"]')?.textContent).toContain('Duplicate output.');
    info.blur();
    expect([...root.querySelectorAll('button')].some((button) => button.textContent?.trim() === 'Continue')).toBe(false);
  } finally {
    restorePopover();
  }
});
