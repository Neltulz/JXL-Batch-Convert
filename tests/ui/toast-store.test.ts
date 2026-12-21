import { afterEach, expect, it, vi } from 'vitest';
import { get } from 'svelte/store';
import { createToastStore } from '../../src/renderer/src/lib/toasts';

afterEach(() => { vi.useRealTimers(); });

it('deduplicates notices and changes keyed messages without retaining an unrelated repeat count', () => {
  const store = createToastStore();
  const id = store.show({ key: 'copy', message: 'Copied', tone: 'success' });
  expect(store.show({ key: 'copy', message: 'Copied', tone: 'success' })).toBe(id);
  expect(get(store).visible[0].count).toBe(2);
  store.show({ key: 'copy', message: 'Copy failed', tone: 'error' });
  expect(get(store).visible[0]).toMatchObject({ id, message: 'Copy failed', count: 1, tone: 'error' });
  const sequence = get(store).announcement!.sequence;
  store.upsert({ key: 'copy', message: 'Copy failed', tone: 'error' });
  expect(get(store).announcement!.sequence).toBe(sequence);
  store.clear();
});

it('pauses and resumes timers for pointer, focus, and hidden windows', () => {
  vi.useFakeTimers();
  const store = createToastStore();
  store.setPageHidden(false);
  const id = store.show({ message: 'Done', durationMs: 1000 });
  vi.advanceTimersByTime(400);
  store.setPaused(id, 'pointer', true);
  store.setPaused(id, 'focus', true);
  vi.advanceTimersByTime(2000);
  store.setPaused(id, 'pointer', false);
  vi.advanceTimersByTime(1000);
  expect(get(store).visible).toHaveLength(1);
  store.setPaused(id, 'focus', false);
  store.setPageHidden(true);
  vi.advanceTimersByTime(2000);
  expect(get(store).visible).toHaveLength(1);
  store.setPageHidden(false);
  vi.advanceTimersByTime(599);
  expect(get(store).visible).toHaveLength(1);
  vi.advanceTimersByTime(1);
  expect(get(store).visible).toHaveLength(0);
});

it('keeps earlier persistent notifications available and exposes the newest first', () => {
  const store = createToastStore();
  for (let i = 1; i <= 6; i++) store.show({ message: `Problem ${i}`, tone: 'error' });
  expect(get(store).visible.map((entry) => entry.message)).toEqual(['Problem 6', 'Problem 5', 'Problem 4', 'Problem 3']);
  expect(get(store).pending).toBe(2);
  expect(get(store).all).toHaveLength(6);
  store.dismiss(get(store).visible[0].id, 'user');
  expect(get(store).visible.map((entry) => entry.message)).toContain('Problem 2');
  store.clear();
});

it('keeps focused notifications visible when newer messages arrive and distinguishes dismissal', () => {
  const store = createToastStore();
  const closed = vi.fn();
  const id = store.upsert({ key: 'sticky', message: 'Fix this', tone: 'error', onDismiss: closed });
  store.setPaused(id, 'focus', true);
  for (let i = 0; i < 5; i++) store.show({ message: `Problem ${i}`, tone: 'warning' });
  expect(get(store).visible.some((entry) => entry.id === id)).toBe(true);
  store.dismissKey('sticky');
  expect(closed).not.toHaveBeenCalled();
  const next = store.upsert({ key: 'sticky', message: 'Fix this', tone: 'error', onDismiss: closed });
  store.dismiss(next, 'user');
  expect(closed).toHaveBeenCalledOnce();
  const pinned = store.upsert({ key: 'pinned', message: 'Encoder unavailable', tone: 'error', dismissible: false });
  store.dismiss(pinned, 'user');
  expect(get(store).all.some((entry) => entry.id === pinned)).toBe(true);
  store.dismissKey('pinned');
  expect(get(store).all.some((entry) => entry.id === pinned)).toBe(false);
  store.clear();
});

it('announces still-relevant messages after a window or modal becomes accessible', () => {
  const store = createToastStore();
  store.setPageHidden(true);
  store.upsert({ key: 'fixed', message: 'Resolved error', tone: 'error' });
  store.dismissKey('fixed');
  store.upsert({ key: 'current', message: 'First error', tone: 'error' });
  store.upsert({ key: 'current', message: 'New warning', tone: 'warning' });
  store.upsert({ key: 'other', message: 'Remaining error', tone: 'error' });
  expect(get(store).politeAnnouncement).toBeNull();
  expect(get(store).urgentAnnouncement).toBeNull();
  store.setPageHidden(false);
  expect(get(store).politeAnnouncement?.message).toBe('New warning');
  expect(get(store).urgentAnnouncement?.message).toBe('Remaining error');
  store.clear();
});

it('releases stale hover and focus pauses when the host is destroyed', () => {
  vi.useFakeTimers();
  const store = createToastStore();
  store.setPageHidden(false);
  const id = store.show({ message: 'Done', durationMs: 1000 });
  store.setPaused(id, 'focus', true);
  store.setPaused(id, 'pointer', true);
  vi.advanceTimersByTime(1000);
  expect(get(store).visible).toHaveLength(1);
  store.releaseInteractionPauses();
  vi.advanceTimersByTime(1000);
  expect(get(store).visible).toHaveLength(0);
});
