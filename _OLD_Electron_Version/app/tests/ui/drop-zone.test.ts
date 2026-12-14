import { afterEach, expect, it, vi } from 'vitest';
import { flushSync } from 'svelte';
import FileQueue from '../../src/renderer/src/components/FileQueue.svelte';
import { AppController } from '../../src/renderer/src/lib/controller.svelte';
import { cleanup, render } from './helpers';

afterEach(cleanup);

it('highlights the empty drop area while dragging and clears it on exit', () => {
  const model = new AppController();
  model.ready = true;
  const root = render(FileQueue, { model });
  const queue = root.querySelector<HTMLElement>('section[aria-label="Input file queue"]')!;
  const zone = queue.querySelector<HTMLElement>('.drop-zone')!;
  expect(zone.textContent).toContain('Drop your images here');
  flushSync(() => zone.dispatchEvent(new Event('dragover', { bubbles: true, cancelable: true })));
  expect(queue.classList.contains('dragging')).toBe(true);
  const leaveWithin = new Event('dragleave', { bubbles: true });
  Object.defineProperty(leaveWithin, 'relatedTarget', { value: zone });
  flushSync(() => zone.dispatchEvent(leaveWithin));
  expect(queue.classList.contains('dragging')).toBe(true);
  flushSync(() => queue.dispatchEvent(new Event('dragleave', { bubbles: true })));
  expect(queue.classList.contains('dragging')).toBe(false);
});

it('keeps a compact drop area after the files and accepts additional files', async () => {
  const model = new AppController();
  model.ready = true;
  model.files = [
    {
      id: 'one',
      name: 'one.png',
      path: 'E:\\one.png',
      directory: 'E:\\',
      extension: '.png',
      size: 1
    }
  ];
  const dropFiles = vi.spyOn(model, 'dropFiles').mockResolvedValue();
  const root = render(FileQueue, { model });
  const zone = root.querySelector<HTMLElement>('.drop-zone.compact')!;
  expect(zone.textContent).toContain('Drop more images here');
  expect(
    root.querySelector('.file-cards')!.compareDocumentPosition(zone) &
      Node.DOCUMENT_POSITION_FOLLOWING
  ).toBeTruthy();
  const file = new File(['data'], 'two.png');
  const event = new Event('drop', { bubbles: true, cancelable: true });
  Object.defineProperty(event, 'dataTransfer', { value: { files: [file] } });
  flushSync(() => zone.dispatchEvent(event));
  expect(dropFiles).toHaveBeenCalledWith([file]);
});

it('does not add a dropped file already in the queue, but keeps same-name files from other folders', async () => {
  const model = new AppController();
  const first = {
    id: 'first',
    name: 'photo.png',
    path: 'E:\\one\\photo.png',
    directory: 'E:\\one',
    extension: '.png',
    size: 1
  };
  const second = {
    ...first,
    id: 'second',
    path: 'E:\\two\\photo.png',
    directory: 'E:\\two'
  };
  model.files = [first];
  Object.defineProperty(window, 'desktop', {
    configurable: true,
    value: {
      addDroppedFiles: vi
        .fn()
        .mockResolvedValue({ files: [first, second], errors: [], cancelled: false })
    }
  });
  try {
    await model.dropFiles([new File(['data'], 'photo.png')]);
    expect(model.files.map((file) => file.path)).toEqual([first.path, second.path]);
  } finally {
    Reflect.deleteProperty(window, 'desktop');
  }
});
