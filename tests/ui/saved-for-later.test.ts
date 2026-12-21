import { afterEach, expect, it, vi } from 'vitest';
import { flushSync } from 'svelte';
import SavedForLater from '../../src/renderer/src/components/files/SavedForLater.svelte';
import { AppController } from '../../src/renderer/src/lib/controller.svelte';
import { cleanup, clickDialogButton, installPopoverStub, render } from './helpers';

let restorePopover: (() => void) | undefined;
afterEach(async () => { await cleanup(); restorePopover?.(); restorePopover = undefined; vi.restoreAllMocks(); });

function setup(count = 2) {
  restorePopover = installPopoverStub();
  const model = new AppController();
  model.ready = true;
  model.savedForLater = Array.from({ length: count }, (_, index) => ({
    id: `saved-${index}`, name: `image-${index}.png`, path: `C:\\pictures\\image-${index}.png`, size: 123
  }));
  const restore = vi.spyOn(model, 'restoreSavedForLater').mockResolvedValue();
  const forget = vi.spyOn(model, 'forgetSavedForLater').mockResolvedValue();
  const root = render(SavedForLater, { model });
  flushSync(() => root.querySelector<HTMLButtonElement>('button')!.click());
  return { root, model, restore, forget };
}

it('restores a single saved entry or all entries using opaque IDs', () => {
  const { root, restore } = setup();
  expect(root.textContent).toContain('does not undo conversion or move files');
  flushSync(() => root.querySelector<HTMLButtonElement>('[aria-label="Restore image-0.png to queue"]')!.click());
  expect(restore).toHaveBeenLastCalledWith(['saved-0']);
  flushSync(() => [...root.querySelectorAll<HTMLButtonElement>('.saved-flyout button')].find((button) => button.textContent?.trim() === 'Restore all')!.click());
  expect(restore).toHaveBeenLastCalledWith(['saved-0', 'saved-1']);
});

it('opens a non-modal flyout and closes it with Escape', () => {
  const { root } = setup();
  const trigger = root.querySelector<HTMLButtonElement>('[aria-label="Saved for later (2)"]')!;
  expect(trigger.getAttribute('aria-expanded')).toBe('true');
  expect(root.querySelector('.saved-flyout[popover="manual"]')).not.toBeNull();
  expect(root.querySelector('dialog')).toBeNull();
  flushSync(() => document.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true, cancelable: true })));
  expect(root.querySelector('.saved-flyout')).toBeNull();
  expect(trigger.getAttribute('aria-expanded')).toBe('false');
  expect(document.activeElement).toBe(trigger);
});

it('confirms forgetting an entry and clearly preserves image files', () => {
  const { root, forget } = setup();
  flushSync(() => root.querySelector<HTMLButtonElement>('[aria-label="Remove image-0.png from saved files"]')!.click());
  expect(root.textContent).toContain('image file will not be deleted');
  expect(forget).not.toHaveBeenCalled();
  clickDialogButton(root, 'Remove entry');
  expect(forget).toHaveBeenCalledWith(['saved-0']);
});

it('paginates large saved lists, displays restore errors, and disables changes during a batch', () => {
  const { root, model } = setup(28);
  flushSync(() => { model.savedForLaterErrors = [{ path: 'C:\\pictures\\image-0.png', fileId: 'saved-0', message: 'The original is unavailable.' }]; });
  expect(root.textContent).toContain('The original is unavailable.');
  expect(root.querySelectorAll('li')).toHaveLength(25);
  expect(root.textContent).not.toContain('image-27.png');
  flushSync(() => [...root.querySelectorAll<HTMLButtonElement>('.saved-flyout button')].find((button) => button.textContent?.trim() === 'Next')!.click());
  expect(root.textContent).toContain('image-27.png');
  flushSync(() => { model.running = true; });
  expect(root.querySelector<HTMLButtonElement>('[aria-label="Restore image-27.png to queue"]')!.disabled).toBe(true);
  expect([...root.querySelectorAll<HTMLButtonElement>('button')].find((button) => button.textContent?.trim() === 'Restore all')!.disabled).toBe(true);
});

it('offers a retry when converted files could not be saved', () => {
  const model = new AppController();
  model.ready = true;
  model.pendingSavedForLaterIds = ['not-yet-saved'];
  const retry = vi.spyOn(model, 'retrySaveSucceededForLater').mockResolvedValue();
  const root = render(SavedForLater, { model });
  const button = root.querySelector<HTMLButtonElement>('[aria-label="Retry saving converted files for later"]')!;
  expect(button).not.toBeNull();
  flushSync(() => button.click());
  expect(retry).toHaveBeenCalledOnce();
  flushSync(() => { model.running = true; });
  expect(button.disabled).toBe(true);
});

it('confirms before dismissing an unsaved retry without deleting files', () => {
  const model = new AppController();
  model.ready = true;
  model.pendingSavedForLaterIds = ['not-yet-saved'];
  const dismiss = vi.spyOn(model, 'dismissPendingSavedForLater');
  const root = render(SavedForLater, { model });
  flushSync(() => root.querySelector<HTMLButtonElement>('[aria-label="Dismiss saving reminder"]')!.click());
  expect(root.textContent).toContain('No image files will be deleted');
  expect(dismiss).not.toHaveBeenCalled();
  clickDialogButton(root, 'Dismiss reminder');
  expect(dismiss).toHaveBeenCalledOnce();
  expect(model.pendingSavedForLaterIds).toEqual([]);
});
