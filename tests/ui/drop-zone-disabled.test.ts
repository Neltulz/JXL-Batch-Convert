import { afterEach, expect, it, vi } from 'vitest';
import { flushSync } from 'svelte';
import FileQueue from '../../src/renderer/src/components/FileQueue.svelte';
import { AppController } from '../../src/renderer/src/lib/controller.svelte';
import { cleanup, render } from './helpers';
import { emit, emitAuthorizedDrop } from './native-drop';

vi.mock('../../src/renderer/src/lib/migration-status', () => ({ backendMigrationComplete: false }));

afterEach(cleanup);
it('refuses native drops and does not highlight while the migration safety gate is active', () => {
  const model = new AppController(); model.ready = true;
  const dropPaths = vi.spyOn(model, 'dropPaths').mockResolvedValue();
  const root = render(FileQueue, { model });
  const queue = root.querySelector<HTMLElement>('section[aria-label="Input file queue"]')!;
  queue.getBoundingClientRect = () => ({ left: 0, top: 0, right: 100, bottom: 100 }) as DOMRect;
  flushSync(() => emit({ type: 'enter', position: { x: 20, y: 20 } }));
  expect(queue.classList.contains('dragging')).toBe(false);
  flushSync(() => emitAuthorizedDrop({ position: { x: 20, y: 20 }, paths: ['E:\\photo.png'] }));
  expect(dropPaths).not.toHaveBeenCalled();
});
