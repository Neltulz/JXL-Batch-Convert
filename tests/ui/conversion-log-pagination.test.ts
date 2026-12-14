import { afterEach, expect, it, vi } from 'vitest';
import { flushSync } from 'svelte';
import ConversionLog from '../../src/renderer/src/components/ConversionLog.svelte';
import { AppController } from '../../src/renderer/src/lib/controller.svelte';
import { cleanup, render } from './helpers';

afterEach(async () => {
  await cleanup();
  Reflect.deleteProperty(window, 'desktop');
});

it('bounds displayed log rows while allowing older entries and results to be reached', () => {
  const model = new AppController();
  model.logs = Array.from({ length: 250 }, (_, id) => ({
    id,
    level: 'info',
    message: `Log ${id}`
  }));
  model.results = Object.fromEntries(
    Array.from({ length: 125 }, (_, id) => [
      String(id),
      {
        name: `File ${id}`,
        status: 'success' as const,
        inputBytes: 100,
        outputBytes: 50
      }
    ])
  );
  const root = render(ConversionLog, { model });
  const buttons = (text: string) =>
    [...root.querySelectorAll<HTMLButtonElement>('button')].find(
      (b) => b.textContent?.trim() === text
    )!;
  expect(root.querySelectorAll('.entries pre')).toHaveLength(100);
  expect(root.querySelectorAll('.entries button').length).toBeLessThanOrEqual(54);
  expect(root.textContent).toContain('Log 249');
  expect(root.textContent).not.toContain('Log 0');
  expect(root.textContent).toContain('File 124');
  expect(root.textContent).not.toContain('File 0:');
  flushSync(() => buttons('Older log').click());
  flushSync(() => buttons('Older log').click());
  expect(root.textContent).toContain('Log 0');
  flushSync(() => buttons('Older results').click());
  flushSync(() => buttons('Older results').click());
  expect(root.textContent).toContain('File 0:');
  expect(Object.keys(model.results)).toHaveLength(125);
  expect(model.logs).toHaveLength(250);
});

it('keeps review and reveal actions available through pagination and filters', () => {
  const model = new AppController();
  model.files = [
    {
      id: 'issue',
      name: 'issue.iff',
      path: 'C:\\issue.iff',
      directory: 'C:\\',
      extension: '.iff',
      size: 1
    }
  ];
  model.results = {
    issue: { name: 'issue.iff', status: 'needs-review', message: 'Choose color' },
    ...Object.fromEntries(
      Array.from({ length: 70 }, (_, id) => [
        `ok${id}`,
        { name: `ok${id}.png`, status: 'success' as const, inputBytes: 3, outputBytes: 2 }
      ])
    )
  };
  const review = vi.spyOn(model, 'openSourceReview');
  const reveal = vi.fn().mockResolvedValue(undefined);
  Object.defineProperty(window, 'desktop', { configurable: true, value: { revealOutput: reveal } });
  const root = render(ConversionLog, { model });
  const button = (text: string) =>
    [...root.querySelectorAll<HTMLButtonElement>('button')].find(
      (b) => b.textContent?.trim() === text
    )!;
  flushSync(() => button('Show failures').click());
  expect(root.textContent).toContain('issue.iff');
  flushSync(() => button('Review source…').click());
  expect(review).toHaveBeenCalledWith('issue');
  flushSync(() => button('Show all').click());
  flushSync(() => button('Show output').click());
  expect(reveal).toHaveBeenCalled();
  flushSync(() => button('Clear log').click());
  expect(root.querySelectorAll('.entries button')).toHaveLength(0);
  expect(Object.keys(model.results)).toHaveLength(71);
});

it('retains non-EXR failures and blocked original actions in the failure filter', () => {
  const model = new AppController();
  model.results = {
    bad: { name: 'broken.png', status: 'error', message: 'Decoder failed' },
    protected: {
      name: 'photo.jpg',
      status: 'success',
      inputBytes: 3,
      outputBytes: 2,
      original: {
        id: 'r',
        fileId: 'protected',
        sourcePath: 'photo.jpg',
        outputPath: 'photo.jxl',
        status: 'blocked',
        reasons: [],
        message: 'Original is locked'
      }
    }
  };
  const root = render(ConversionLog, { model });
  const filter = [...root.querySelectorAll<HTMLButtonElement>('button')].find(
    (button) => button.textContent?.trim() === 'Show failures'
  )!;
  flushSync(() => filter.click());
  expect(root.textContent).toContain('broken.png: Decoder failed');
  expect(root.textContent).toContain('Original is locked');
});

it('keeps the rendered result list bounded for 2,487 files', () => {
  const model = new AppController();
  model.results = Object.fromEntries(
    Array.from({ length: 2487 }, (_, id) => [
      `f${id}`,
      {
        name: `image-${id}.jpg`,
        status: 'success' as const,
        inputBytes: 1,
        outputBytes: 1
      }
    ])
  );
  const root = render(ConversionLog, { model });
  expect(root.querySelectorAll('.entries button').length).toBeLessThanOrEqual(52);
  expect(root.textContent).toContain('image-2486.jpg');
  expect(root.textContent).not.toContain('image-0.jpg');
  expect(Object.keys(model.results)).toHaveLength(2487);
});
