import { afterEach, expect, it, vi } from 'vitest';
import { flushSync } from 'svelte';
import FileQueue from '../../src/renderer/src/components/FileQueue.svelte';
import { AppController } from '../../src/renderer/src/lib/controller.svelte';
import { cleanup, clickDialogButton, render } from './helpers';

afterEach(async () => { await cleanup(); vi.restoreAllMocks(); Reflect.deleteProperty(window, 'desktop'); });

function setup() {
  const model = new AppController();
  model.ready = true;
  model.files = ['a', 'b', 'c', 'd'].map((id) => ({
    id, name: `${id}.png`, path: `C:\\${id}.png`, directory: 'C:\\', extension: '.png', size: 1
  }));
  const root = render(FileQueue, { model });
  const select = (index: number, options: MouseEventInit = {}) => {
    const button = root.querySelectorAll<HTMLButtonElement>('.file-select')[index];
    flushSync(() => button.dispatchEvent(new MouseEvent('click', { bubbles: true, ...options })));
  };
  return { root, model, select };
}

it('supports single, toggle and range selection without changing queue order', () => {
  const { root, model, select } = setup();
  select(0);
  expect(model.selectedFileIds).toEqual(['a']);
  select(2, { ctrlKey: true });
  expect(model.selectedFileIds).toEqual(['a', 'c']);
  expect(root.querySelectorAll('.file-select[aria-pressed="true"]')).toHaveLength(2);
  select(3, { shiftKey: true });
  expect(model.selectedFileIds).toEqual(['c', 'd']);
  select(2, { metaKey: true });
  expect(model.selectedFileIds).toEqual(['d']);
  expect(model.files.map((file) => file.id)).toEqual(['a', 'b', 'c', 'd']);
});

it('exposes selection actions and saves the selected entries', () => {
  const { root, model } = setup();
  const save = vi.spyOn(model, 'saveSelectedForLater').mockResolvedValue();
  const action = (label: string) => root.querySelector<HTMLButtonElement>(`button[aria-label="${label}"]`)!;
  flushSync(() => action('Select all files').click());
  expect(model.selectedFileIds).toEqual(['a', 'b', 'c', 'd']);
  flushSync(() => { model.scanning = true; });
  expect(action('Save selected for later').disabled).toBe(true);
  flushSync(() => { model.scanning = false; model.sessionRestoring = true; });
  expect(action('Save selected for later').disabled).toBe(true);
  flushSync(() => { model.sessionRestoring = false; });
  flushSync(() => action('Invert selection').click());
  expect(model.selectedFileIds).toEqual([]);
  flushSync(() => action('Invert selection').click());
  flushSync(() => action('Save selected for later').click());
  expect(save).toHaveBeenCalledOnce();
  flushSync(() => action('Deselect all files').click());
  expect(model.selectedFileIds).toEqual([]);
});

it('confirms removal of the selected set and leaves source images untouched', () => {
  const { root, model, select } = setup();
  const remove = vi.spyOn(model, 'removeSelected').mockResolvedValue();
  select(0);
  select(2, { ctrlKey: true });
  flushSync(() => root.querySelector<HTMLButtonElement>('button[aria-label="Remove selected"]')!.click());
  expect(root.textContent).toContain('Remove 2 selected files');
  expect(root.textContent).toContain('Source files will not be deleted');
  expect(remove).not.toHaveBeenCalled();
  clickDialogButton(root, 'Remove selected');
  expect(remove).toHaveBeenCalledOnce();
});
