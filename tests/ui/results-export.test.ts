import { afterEach, expect, it, vi } from 'vitest';
import { AppController } from '../../src/renderer/src/lib/controller.svelte';
import type { OriginalReview } from '../../src/shared/types';
import { flushSync } from 'svelte';
import RecoveryPanel from '../../src/renderer/src/components/files/RecoveryPanel.svelte';
import { cleanup, render } from './helpers';

afterEach(async () => {
  await cleanup();
  Reflect.deleteProperty(window, 'desktop');
});

const original: OriginalReview = {
  id: 'journal-id',
  fileId: 'source-id',
  sourcePath: 'C:\\in\\photo.png',
  outputPath: 'C:\\out\\photo.jxl',
  status: 'blocked',
  reasons: ['Source identity changed.'],
  message: 'Original action was blocked.'
};

it('exports successful conversion independently from a blocked original action', async () => {
  const model = new AppController();
  const exportResults = vi.fn(async () => true);
  Object.defineProperty(window, 'desktop', { configurable: true, value: { exportResults } });
  model.handleConversion({
    type: 'file',
    fileId: original.fileId,
    name: 'photo.png',
    status: 'success',
    message: 'Converted.',
    inputBytes: 100,
    outputBytes: 50,
    outputPath: original.outputPath,
    original
  });
  // Closing the review must not erase independent original-action results.
  model.originalReviews = [];
  await model.exportResults();
  expect(exportResults).toHaveBeenCalledWith([
    {
      name: 'photo.png',
      status: 'success',
      message: 'Converted.',
      inputBytes: 100,
      outputBytes: 50,
      outputPath: original.outputPath,
      original
    }
  ]);
});

it.each(['retry', 'review'] as const)(
  'exports the latest original-action outcome after %s without changing conversion success',
  async (method) => {
    const model = new AppController();
    const moved: OriginalReview = {
      ...original,
      status: 'moved',
      destinationPath: 'C:\\in\\Originals\\photo [original].png',
      message: 'Original moved.'
    };
    const exportResults = vi.fn(async () => true);
    Object.defineProperty(window, 'desktop', {
      configurable: true,
      value: {
        exportResults,
        retryOriginal: vi.fn(async () => moved),
        reviewOriginal: vi.fn(async () => moved)
      }
    });
    model.handleConversion({
      type: 'file',
      fileId: original.fileId,
      name: 'photo.png',
      status: 'success',
      message: 'Converted.',
      outputPath: original.outputPath,
      original
    });
    model.originalReviews = [original];
    if (method === 'retry') await model.retryOriginal(original.id);
    else await model.reviewOriginal(original.id, 'move');
    await model.exportResults();
    expect(exportResults).toHaveBeenLastCalledWith([
      expect.objectContaining({
        name: 'photo.png',
        status: 'success',
        outputPath: original.outputPath,
        original: moved
      })
    ]);
  }
);

it('exports archived outcomes with the latest reviewed original action', async () => {
  const model = new AppController();
  const moved: OriginalReview = { ...original, status: 'moved', message: 'Moved.' };
  const exportResults = vi.fn(async () => true);
  Object.defineProperty(window, 'desktop', {
    configurable: true,
    value: { exportResults, retryOriginal: vi.fn(async () => moved) }
  });
  model.archivedQueues = [
    {
      path: 'archive.json',
      files: [],
      results: [{ name: 'photo.png', status: 'success', original }]
    }
  ];
  await model.retryOriginal(original.id);
  await model.exportResults(model.archivedQueues[0].results);
  expect(exportResults).toHaveBeenCalledWith([
    expect.objectContaining({ status: 'success', original: moved })
  ]);
  expect(model.files).toEqual([]);
});

it('retains the conversion failure reason in exported results', async () => {
  const model = new AppController();
  const exportResults = vi.fn(async () => true);
  Object.defineProperty(window, 'desktop', { configurable: true, value: { exportResults } });
  model.handleConversion({
    type: 'file',
    fileId: 'failed',
    name: 'bad.png',
    status: 'error',
    message: 'Independent decoding failed.'
  });
  await model.exportResults();
  expect(exportResults).toHaveBeenCalledWith([
    expect.objectContaining({ status: 'error', message: 'Independent decoding failed.' })
  ]);
});

it('routes saved and archived Show output buttons through trusted record selectors', () => {
  const model = new AppController();
  const revealSavedOutput = vi.fn(async () => {});
  Object.defineProperty(window, 'desktop', { configurable: true, value: { revealSavedOutput } });
  model.previousResults = [
    { name: 'saved.png', status: 'success', outputPath: 'C:\\out\\saved.jxl' }
  ];
  model.archivedQueues = [
    {
      path: 'trusted-archive.json',
      files: [],
      results: [{ name: 'archived.png', status: 'success', outputPath: 'C:\\out\\archived.jxl' }]
    }
  ];
  const root = render(RecoveryPanel, { model });
  for (const label of ['Previous batch results', 'Archived batch records', 'trusted-archive.json'])
    flushSync(() =>
      [...root.querySelectorAll<HTMLElement>('[role="button"]')]
        .find((item) => item.textContent?.includes(label))!
        .click()
    );
  const buttons = [...root.querySelectorAll('button')].filter(
    (button) => button.textContent?.trim() === 'Show output'
  );
  expect(buttons).toHaveLength(2);
  flushSync(() => buttons[0].click());
  expect(revealSavedOutput).toHaveBeenLastCalledWith({
    resultIndex: 0,
    expectedOutputPath: 'C:\\out\\saved.jxl'
  });
  flushSync(() => buttons[1].click());
  expect(revealSavedOutput).toHaveBeenLastCalledWith({
    archivePath: 'trusted-archive.json',
    resultIndex: 0,
    expectedOutputPath: 'C:\\out\\archived.jxl'
  });
});

it('clears each recovery history section after the main process confirms it', async () => {
  const clearPreviousResults = vi.fn().mockResolvedValue(undefined);
  const clearArchivedQueues = vi.fn().mockResolvedValue(undefined);
  Object.defineProperty(window, 'desktop', {
    configurable: true,
    value: { clearPreviousResults, clearArchivedQueues }
  });
  const model = new AppController();
  model.previousResults = [{ name: 'saved.png', status: 'error' }];
  model.archivedQueues = [{ path: 'archive.json', files: [] }];
  const root = render(RecoveryPanel, { model });
  const button = (text: string) =>
    [...root.querySelectorAll('button')].find((item) => item.textContent?.trim() === text)!;
  flushSync(() =>
    [...root.querySelectorAll<HTMLElement>('[role="button"]')]
      .find((item) => item.textContent?.includes('Previous batch results'))!
      .click()
  );
  flushSync(() => button('Clear previous results').click());
  await vi.waitFor(() => expect(model.previousResults).toEqual([]));
  flushSync(() =>
    [...root.querySelectorAll<HTMLElement>('[role="button"]')]
      .find((item) => item.textContent?.includes('Archived batch records'))!
      .click()
  );
  flushSync(() => button('Clear archived records').click());
  await vi.waitFor(() => expect(model.archivedQueues).toEqual([]));
  expect(clearPreviousResults).toHaveBeenCalledOnce();
  expect(clearArchivedQueues).toHaveBeenCalledOnce();
});
