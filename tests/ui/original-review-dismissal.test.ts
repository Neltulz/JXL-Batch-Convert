import { afterEach, expect, it, vi } from 'vitest';
import { flushSync } from 'svelte';
import OriginalReview from '../../src/renderer/src/components/OriginalReview.svelte';
import { AppController } from '../../src/renderer/src/lib/controller.svelte';
import { cleanup, installPopoverStub, keyboard, render } from './helpers';

afterEach(async () => {
  await cleanup();
  Reflect.deleteProperty(window, 'desktop');
});
it('closes and reopens reviews, then dismisses one or all only after persistence', async () => {
  const dismiss = vi.fn().mockResolvedValue(undefined);
  Object.defineProperty(window, 'desktop', {
    configurable: true,
    value: { dismissOriginalReviews: dismiss }
  });
  const model = new AppController();
  model.originalReviews = ['one', 'two'].map((id) => ({
    id,
    fileId: id,
    sourcePath: id,
    outputPath: 'out',
    status: 'kept',
    reasons: [],
    message: ''
  }));
  const root = render(OriginalReview, { model });
  const button = (name: string) =>
    [...root.querySelectorAll('button')].find((b) => b.textContent?.trim() === name)!;
  flushSync(() => button('Close review').click());
  expect(model.originalReviews).toHaveLength(2);
  expect(root.textContent).not.toContain('one');
  flushSync(() => button('Open original file review (2)').click());
  expect(root.textContent).toContain('one');
  flushSync(() => button('Dismiss').click());
  expect(dismiss).not.toHaveBeenCalled();
  flushSync(() => button('Cancel').click());
  expect(model.originalReviews).toHaveLength(2);
  flushSync(() => button('Dismiss').click());
  flushSync(() => button('Dismiss entry').click());
  await vi.waitFor(() => {
    flushSync();
    expect(model.originalReviews).toHaveLength(1);
  });
  expect(dismiss).toHaveBeenCalledWith(['one']);
  flushSync(() => button('Dismiss all').click());
  expect(model.originalReviews).toHaveLength(1);
  flushSync(() => [...root.querySelectorAll('dialog button')].find((b) => b.textContent?.trim() === 'Dismiss all')!.click());
  await vi.waitFor(() => {
    flushSync();
    expect(model.originalReviews).toHaveLength(0);
  });
  expect(dismiss).toHaveBeenLastCalledWith(['two']);
});
it('keeps entries visible when dismissal fails', async () => {
  Object.defineProperty(window, 'desktop', {
    configurable: true,
    value: { dismissOriginalReviews: vi.fn().mockRejectedValue(new Error('Cannot save dismissal')) }
  });
  const model = new AppController();
  model.originalReviews = [
    {
      id: 'one',
      fileId: 'one',
      sourcePath: 'one',
      outputPath: 'out',
      status: 'kept',
      reasons: [],
      message: ''
    }
  ];
  const root = render(OriginalReview, { model });
  flushSync(() =>
    [...root.querySelectorAll('button')].find((b) => b.textContent?.trim() === 'Dismiss')!.click()
  );
  flushSync(() => [...root.querySelectorAll('dialog button')].find((b) => b.textContent?.trim() === 'Dismiss entry')!.click());
  await vi.waitFor(() => expect(model.error).toBe('Cannot save dismissal'));
  expect(model.originalReviews).toHaveLength(1);
});

it('shows a live retained original and dismisses it without changing its conversion result', () => {
  const model = new AppController();
  const persist = vi.fn();
  Object.defineProperty(window, 'desktop', { configurable: true, value: { dismissOriginalReviews: persist } });
  const root = render(OriginalReview, { model });
  const path = 'C:\\in\\photo.png';
  flushSync(() => {
    model.handleConversion({
      type: 'file', fileId: 'photo', name: 'photo.png', status: 'success',
      message: 'Converted.', outputPath: 'C:\\out\\photo.jxl'
    });
    model.handleConversion({
      type: 'original-action-result', fileId: 'photo', sourcePath: path, status: 'kept',
      message: 'Protected original retained for review.', canMove: true
    });
  });
  expect(root.textContent).toContain('photo.png');
  expect(root.textContent).toContain('Move to folder…');
  expect(model.results.photo).toMatchObject({ status: 'success', original: { status: 'kept', sourcePath: path } });
  flushSync(() => [...root.querySelectorAll('button')].find((button) => button.textContent?.trim() === 'Dismiss')!.click());
  flushSync(() => [...root.querySelectorAll('dialog button')].find((button) => button.textContent?.trim() === 'Dismiss entry')!.click());
  expect(root.textContent).toContain('No original files to review.');
  expect(persist).not.toHaveBeenCalled();
  expect(model.results.photo.original?.status).toBe('kept');
});

it('shows sidebar reviews during a batch and disables all actions that change them', () => {
  const model = new AppController();
  model.running = true;
  const root = render(OriginalReview, { model });
  const recovery = render(OriginalReview, { model, recovery: true });
  expect(root.textContent).toContain('No original files to review.');

  flushSync(() => {
    model.sessionOriginalReviews.photo = {
      review: {
        id: 'photo', fileId: 'photo', sourcePath: 'C:\\in\\photo.png', outputPath: 'C:\\out\\photo.jxl',
        status: 'failed', reasons: ['Folder is read-only.'], message: 'Could not move the original.',
        retryAction: 'move', retryStorage: 'saved', destinationPath: 'C:\\archive\\photo.png'
      },
      canMove: true
    };
  });
  expect(recovery.querySelector('article')).toBeNull();
  expect(root.querySelector('article')?.dataset.tone).toBe('danger');
  expect(root.textContent).toContain('Actions are available after the batch ends.');
  const buttons = [...root.querySelectorAll<HTMLButtonElement>('button')];
  expect(buttons.filter((button) => button.disabled).map((button) => button.textContent?.trim()))
    .toEqual(['Dismiss all', 'Hide until refresh', 'Retry move…', 'Move to folder…']);
  expect(buttons.find((button) => button.textContent?.trim() === 'Hide until refresh')?.closest('.entry-heading')).not.toBeNull();

  const restorePopover = installPopoverStub();
  try {
    const details = root.querySelector<HTMLElement>('[aria-label="Original file details for photo.png"]')!;
    keyboard(details, 'Enter');
    expect(details.getAttribute('aria-describedby')).toBe('shared-no-lag-tooltip');
    const tooltip = document.getElementById('shared-no-lag-tooltip')!;
    expect(tooltip.textContent).toContain('C:\\in\\photo.png');
    expect(tooltip.textContent).toContain('C:\\out\\photo.jxl');
    expect(tooltip.textContent).toContain('C:\\archive\\photo.png');
    expect(tooltip.textContent).toContain('Folder is read-only.');
    expect(tooltip.textContent).toContain('Saved for later');
    keyboard(details, 'Escape');
  } finally {
    restorePopover();
  }

  flushSync(() => { model.running = false; });
  expect(buttons.every((button) => !button.disabled)).toBe(true);
  expect(recovery.textContent).toContain('Retry original move…');
});

it('confirms the full source path before invoking the move-folder action', async () => {
  const model = new AppController();
  const reviewOriginal = vi.spyOn(model, 'reviewOriginal').mockResolvedValue(undefined);
  const sourcePath = 'C:\\in\\photo.png';
  model.sessionOriginalReviews.photo = {
    review: {
      id: 'photo', fileId: 'photo', sourcePath, outputPath: 'C:\\out\\photo.jxl',
      status: 'kept', reasons: [], message: 'Protected original retained.'
    },
    canMove: true
  };
  const root = render(OriginalReview, { model });
  const button = (label: string) => [...root.querySelectorAll('button')]
    .find((item) => item.textContent?.trim() === label)!;

  flushSync(() => button('Move to folder…').click());
  expect(root.querySelector('dialog')?.textContent).toContain(sourcePath);
  expect(reviewOriginal).not.toHaveBeenCalled();
  flushSync(() => button('Choose folder').click());
  await vi.waitFor(() => expect(reviewOriginal).toHaveBeenCalledExactlyOnceWith('photo', 'move'));
});
