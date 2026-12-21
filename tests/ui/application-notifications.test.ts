import { afterEach, expect, it, vi } from 'vitest';
import { flushSync } from 'svelte';
import { get } from 'svelte/store';
import ApplicationNotifications from '../../src/renderer/src/components/ApplicationNotifications.svelte';
import { AppController } from '../../src/renderer/src/lib/controller.svelte';
import { toasts } from '../../src/renderer/src/lib/toasts';
import { cleanup, render } from './helpers';

afterEach(async () => { await cleanup(); toasts.clear(); vi.restoreAllMocks(); });

it('reports repeated application errors, keeps diagnostics, and clears the matching error on dismissal', () => {
  const model = new AppController();
  const root = render(ApplicationNotifications, { model, sessionFailed: false, onRetrySession: () => {} });
  flushSync(() => { model.error = 'No verified unchanged output is available for this file.'; });
  expect(root.textContent).toContain('No verified unchanged output is available for this file.');
  flushSync(() => { model.error = 'No verified unchanged output is available for this file.'; });
  expect(get(toasts).all.find((toast) => toast.message === model.error)?.count).toBe(2);
  expect(model.error).toContain('No verified unchanged output');
  flushSync(() => root.querySelector<HTMLButtonElement>('[aria-label="Dismiss notification"]')!.click());
  expect(model.error).toBe('');
  expect(get(toasts).all).toHaveLength(0);
});

it('keeps encoder recovery actions available until the encoder is available', () => {
  const model = new AppController();
  model.ready = true;
  model.info = { ...model.info, encoderExists: false, bundledEncoderPath: '' };
  const select = vi.spyOn(model, 'selectEncoder').mockResolvedValue();
  const root = render(ApplicationNotifications, { model, sessionFailed: false, onRetrySession: () => {} });
  const buttons = [...root.querySelectorAll<HTMLButtonElement>('button')];
  const choose = buttons.find((button) => button.textContent?.trim() === 'Select encoder…')!;
  expect(buttons.find((button) => button.textContent?.trim() === 'Use bundled encoder')?.disabled).toBe(true);
  flushSync(() => choose.click());
  expect(select).toHaveBeenCalledOnce();
  flushSync(() => { model.info = { ...model.info, encoderExists: true }; });
  expect(get(toasts).all.some((toast) => toast.message.includes('encoder is unavailable'))).toBe(false);
});

it('keeps session restoration retry available without duplicating its error', () => {
  const model = new AppController();
  model.error = 'Could not restore the conversion session. Retry before starting or changing the queue.';
  const retry = vi.fn();
  const root = render(ApplicationNotifications, { model, sessionFailed: true, onRetrySession: retry });
  expect(get(toasts).all).toHaveLength(1);
  const button = [...root.querySelectorAll<HTMLButtonElement>('button')].find((entry) => entry.textContent?.trim() === 'Retry session restoration')!;
  flushSync(() => button.click());
  expect(retry).toHaveBeenCalledOnce();
  expect(model.error).toContain('Could not restore');
});
