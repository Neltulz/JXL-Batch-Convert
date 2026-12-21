import { afterEach, expect, it, vi } from 'vitest';
import { flushSync } from 'svelte';
import ToastHost from '../../src/renderer/src/components/ui/feedback/ToastHost.svelte';
import { toasts } from '../../src/renderer/src/lib/toasts';
import { cleanup, render } from './helpers';

afterEach(async () => { await cleanup(); toasts.clear(); toasts.setPageHidden(false); vi.useRealTimers(); vi.restoreAllMocks(); });

it('shows accessible notifications without dismissing pinned actions and expands earlier items', () => {
  const root = render(ToastHost, {});
  const action = vi.fn();
  flushSync(() => {
    for (let i = 0; i < 5; i++) toasts.show({ message: `Error ${i}`, tone: 'error' });
    toasts.upsert({ key: 'encoder', message: 'Encoder unavailable', tone: 'warning', dismissible: false, actions: [{ label: 'Select encoder', action }] });
  });
  expect(root.querySelectorAll('.toast')).toHaveLength(4);
  expect(root.textContent).toContain('Encoder unavailable');
  expect(root.textContent).toContain('Show 2 earlier notifications');
  expect(root.querySelector('[aria-live="assertive"]')?.textContent).toContain('Error 4');
  expect(root.querySelector('[aria-live="polite"]')?.textContent).toContain('Encoder unavailable');
  flushSync(() => [...root.querySelectorAll('button')].find((button) => button.textContent?.trim() === 'Select encoder')!.click());
  expect(action).toHaveBeenCalledOnce();
  expect(root.querySelector('[data-tone="warning"] [aria-label="Dismiss notification"]')).toBeNull();
  flushSync(() => root.querySelector<HTMLButtonElement>('.expand')!.click());
  expect(root.querySelectorAll('.toast')).toHaveLength(6);
  expect(root.textContent).toContain('Error 0');
});

it('calls the dismissal callback only for an explicit close', () => {
  const root = render(ToastHost, {});
  const onDismiss = vi.fn();
  flushSync(() => { toasts.upsert({ key: 'main-error', message: 'Unable to reveal output', tone: 'error', onDismiss }); });
  flushSync(() => root.querySelector<HTMLButtonElement>('[aria-label="Dismiss notification"]')!.click());
  expect(onDismiss).toHaveBeenCalledOnce();
  expect(root.querySelector('.toast')).toBeNull();
});

it('pauses expiry while a native dialog obscures the toast', async () => {
  vi.useFakeTimers();
  const root = render(ToastHost, {});
  flushSync(() => { toasts.show({ message: 'Saved', durationMs: 1000 }); });
  await vi.advanceTimersByTimeAsync(400);
  const dialog = document.createElement('dialog');
  dialog.setAttribute('open', '');
  document.body.append(dialog);
  await vi.advanceTimersByTimeAsync(0);
  await vi.advanceTimersByTimeAsync(2000);
  expect(root.textContent).toContain('Saved');
  dialog.remove();
  await vi.advanceTimersByTimeAsync(0);
  await vi.advanceTimersByTimeAsync(599);
  expect(root.textContent).toContain('Saved');
  await vi.advanceTimersByTimeAsync(1);
  flushSync();
  expect(root.querySelector('.toast')).toBeNull();
});
