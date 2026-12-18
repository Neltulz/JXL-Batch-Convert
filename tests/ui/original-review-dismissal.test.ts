import { afterEach, expect, it, vi } from 'vitest';
import { flushSync } from 'svelte';
import OriginalReview from '../../src/renderer/src/components/OriginalReview.svelte';
import { AppController } from '../../src/renderer/src/lib/controller.svelte';
import { cleanup, render } from './helpers';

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
  await vi.waitFor(() => {
    flushSync();
    expect(model.originalReviews).toHaveLength(1);
  });
  expect(dismiss).toHaveBeenCalledWith(['one']);
  flushSync(() => button('Dismiss all').click());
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
  expect(root.textContent).toContain(path);
  expect(root.textContent).toContain('Choose folder to move original…');
  expect(model.results.photo).toMatchObject({ status: 'success', original: { status: 'kept', sourcePath: path } });
  flushSync(() => [...root.querySelectorAll('button')].find((button) => button.textContent?.trim() === 'Dismiss')!.click());
  expect(root.textContent).not.toContain(path);
  expect(persist).not.toHaveBeenCalled();
  expect(model.results.photo.original?.status).toBe('kept');
});
