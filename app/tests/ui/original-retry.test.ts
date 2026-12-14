import { afterEach, expect, it, vi } from 'vitest';
import { AppController } from '../../src/renderer/src/lib/controller.svelte';
import type { OriginalReview } from '../../src/shared/types';

afterEach(() => Reflect.deleteProperty(window, 'desktop'));

it.each(['retry', 'review'] as const)(
  'updates a recovered source path after a successful %s move',
  async (method) => {
    const model = new AppController();
    model.files = [
      {
        id: 'current-id',
        path: 'C:\\in\\photo.png',
        name: 'photo.png',
        directory: 'C:\\in',
        extension: '.png',
        size: 42
      }
    ];
    const review: OriginalReview = {
      id: 'review',
      fileId: 'previous-session-id',
      sourcePath: 'C:\\in\\photo.png',
      outputPath: 'C:\\in\\photo.jxl',
      destinationPath: 'C:\\in\\Originals\\photo [original].png',
      status: 'moved',
      reasons: [],
      message: 'Moved.'
    };
    model.originalReviews = [{ ...review, status: 'blocked' }];
    Object.defineProperty(window, 'desktop', {
      configurable: true,
      value: {
        retryOriginal: vi.fn(async () => review),
        reviewOriginal: vi.fn(async () => review)
      }
    });
    if (method === 'retry') await model.retryOriginal(review.id);
    else await model.reviewOriginal(review.id, 'move');
    expect(model.files[0]).toMatchObject({
      id: 'current-id',
      path: review.destinationPath,
      name: 'photo [original].png',
      directory: 'C:\\in\\Originals'
    });
    expect(model.originalReviews[0].status).toBe('moved');
  }
);

it.each(['deleted', 'recycled'] as const)(
  'removes a %s original and clears its queue selection after retry',
  async (status) => {
    const model = new AppController();
    model.files = [
      {
        id: 'current-id',
        path: 'C:\\in\\photo.png',
        name: 'photo.png',
        directory: 'C:\\in',
        extension: '.png',
        size: 42
      }
    ];
    model.selectedId = 'current-id';
    const review: OriginalReview = {
      id: 'review',
      fileId: 'previous-session-id',
      sourcePath: 'C:\\in\\photo.png',
      outputPath: 'C:\\in\\photo.jxl',
      status,
      reasons: [],
      message: 'Removed.'
    };
    Object.defineProperty(window, 'desktop', {
      configurable: true,
      value: {
        retryOriginal: vi.fn(async () => review)
      }
    });
    await model.retryOriginal(review.id);
    expect(model.files).toEqual([]);
    expect(model.selectedId).toBe('');
  }
);
