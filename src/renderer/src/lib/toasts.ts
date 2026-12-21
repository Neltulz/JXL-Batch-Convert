import { writable } from 'svelte/store';

export type ToastTone = 'info' | 'success' | 'warning' | 'error';
export interface ToastInput {
  message: string;
  tone?: ToastTone;
  /** Zero makes the notification persistent until dismissed. */
  durationMs?: number;
  /** Reuse a key to update an existing notification instead of stacking copies. */
  key?: string;
  dismissible?: boolean;
  onDismiss?: () => void;
  actions?: ToastAction[];
}
export interface ToastAction { label: string; action: () => void; disabled?: boolean }
export interface ToastEntry {
  id: number;
  message: string;
  tone: ToastTone;
  count: number;
  dismissible: boolean;
  actions: ToastAction[];
}
export interface ToastState {
  visible: ToastEntry[];
  all: ToastEntry[];
  pending: number;
  announcement: { sequence: number; message: string; tone: ToastTone } | null;
  politeAnnouncement: { sequence: number; message: string } | null;
  urgentAnnouncement: { sequence: number; message: string } | null;
}
type InternalToast = ToastEntry & {
  key: string;
  durationMs: number;
  remaining: number;
  startedAt: number;
  timer?: ReturnType<typeof setTimeout>;
  pauses: Set<string>;
  onDismiss?: () => void;
};

const VISIBLE_LIMIT = 4;
const DEFAULT_DURATION = 6000;

/** A queue independent of any component, so a message cannot change layout. */
export function createToastStore() {
  const state = writable<ToastState>({ visible: [], all: [], pending: 0, announcement: null, politeAnnouncement: null, urgentAnnouncement: null });
  let entries: InternalToast[] = [];
  let nextId = 0;
  let sequence = 0;
  let announcement: ToastState['announcement'] = null;
  let politeAnnouncement: ToastState['politeAnnouncement'] = null;
  let urgentAnnouncement: ToastState['urgentAnnouncement'] = null;
  let pageHidden = typeof document !== 'undefined' && document.hidden;
  let deferredPolite: { id: number; notice: NonNullable<ToastState['announcement']> } | null = null;
  let deferredUrgent: { id: number; notice: NonNullable<ToastState['announcement']> } | null = null;

  function visibleEntries(): InternalToast[] {
    const visible = entries.slice(0, VISIBLE_LIMIT);
    const focused = entries.find((entry) => entry.pauses.has('focus'));
    if (focused && !visible.includes(focused) && visible.length) visible[visible.length - 1] = focused;
    return visible;
  }
  function publish() {
    const all = entries.map(({ id, message, tone, count, dismissible, actions }) => ({ id, message, tone, count, dismissible, actions }));
    const visibleIds = new Set(visibleEntries().map((entry) => entry.id));
    state.set({
      visible: all.filter((entry) => visibleIds.has(entry.id)),
      all,
      pending: Math.max(0, entries.length - VISIBLE_LIMIT),
      announcement,
      politeAnnouncement,
      urgentAnnouncement
    });
  }
  function cancelTimer(entry: InternalToast) {
    if (entry.timer !== undefined) {
      clearTimeout(entry.timer);
      entry.timer = undefined;
      entry.remaining = Math.max(0, entry.remaining - (Date.now() - entry.startedAt));
    }
  }
  function startVisible() {
    const visible = new Set(visibleEntries());
    entries.forEach((entry) => {
      if (!visible.has(entry) || pageHidden || entry.pauses.size || entry.durationMs === 0) {
        cancelTimer(entry);
      } else if (entry.timer === undefined) {
        entry.startedAt = Date.now();
        entry.timer = setTimeout(() => dismiss(entry.id), entry.remaining);
      }
    });
  }
  function dismiss(id: number, reason: 'user' | 'timeout' | 'programmatic' = 'programmatic') {
    const entry = entries.find((item) => item.id === id);
    if (!entry || (reason === 'user' && !entry.dismissible)) return;
    cancelTimer(entry);
    entries = entries.filter((item) => item.id !== id);
    startVisible();
    publish();
    if (reason === 'user') entry.onDismiss?.();
  }
  function add(input: ToastInput, upsert: boolean): number {
    const message = input.message.trim();
    if (!message) return 0;
    const tone = input.tone ?? 'info';
    const key = input.key ?? `${tone}:${message}`;
    const durationMs = input.durationMs === undefined
      ? (tone === 'error' || tone === 'warning' ? 0 : DEFAULT_DURATION)
      : Math.max(0, Number.isFinite(input.durationMs) ? input.durationMs : DEFAULT_DURATION);
    let entry = entries.find((item) => item.key === key);
    let announce = true;
    if (entry) {
      const changed = entry.message !== message || entry.tone !== tone || entry.durationMs !== durationMs;
      announce = !upsert || changed;
      if (announce) cancelTimer(entry);
      entry.message = message;
      entry.tone = tone;
      entry.durationMs = durationMs;
      if (announce) entry.remaining = durationMs;
      if (!upsert) entry.count = changed ? 1 : entry.count + 1;
      else if (changed) entry.count = 1;
      entry.dismissible = input.dismissible ?? true;
      entry.actions = input.actions?.slice(0, 2) ?? [];
      entry.onDismiss = input.onDismiss;
      if (announce) entries = [entry, ...entries.filter((item) => item !== entry)];
    } else {
      entry = { id: ++nextId, key, message, tone, count: 1, dismissible: input.dismissible ?? true, actions: input.actions?.slice(0, 2) ?? [], onDismiss: input.onDismiss, durationMs, remaining: durationMs, startedAt: 0, pauses: new Set() };
      entries.unshift(entry);
    }
    if (announce) {
      const notice = { sequence: ++sequence, message: entry.count > 1 ? `${message} (repeated ${entry.count} times)` : message, tone };
      if (pageHidden) {
        if (deferredUrgent?.id === entry.id) deferredUrgent = null;
        if (deferredPolite?.id === entry.id) deferredPolite = null;
        if (tone === 'error') deferredUrgent = { id: entry.id, notice };
        else deferredPolite = { id: entry.id, notice };
      } else {
        announcement = notice;
        if (tone === 'error') urgentAnnouncement = notice;
        else politeAnnouncement = notice;
      }
    }
    startVisible();
    publish();
    return entry.id;
  }
  function show(input: ToastInput): number { return add(input, false); }
  function upsert(input: ToastInput): number { return add(input, true); }
  function dismissKey(key: string) {
    const entry = entries.find((item) => item.key === key);
    if (entry) dismiss(entry.id);
  }
  function setPaused(id: number, reason: string, paused: boolean) {
    const entry = entries.find((item) => item.id === id);
    if (!entry) return;
    if (paused) entry.pauses.add(reason);
    else entry.pauses.delete(reason);
    startVisible();
    if (reason === 'focus') publish();
  }
  function setPageHidden(hidden: boolean) {
    if (pageHidden === hidden) return;
    pageHidden = hidden;
    startVisible();
    if (!hidden) {
      if (deferredPolite && entries.some((entry) => entry.id === deferredPolite!.id)) {
        politeAnnouncement = deferredPolite.notice;
        announcement = deferredPolite.notice;
      }
      if (deferredUrgent && entries.some((entry) => entry.id === deferredUrgent!.id)) {
        urgentAnnouncement = deferredUrgent.notice;
        announcement = deferredUrgent.notice;
      }
      deferredPolite = null;
      deferredUrgent = null;
      publish();
    }
  }
  function releaseInteractionPauses() {
    for (const entry of entries) {
      entry.pauses.delete('pointer');
      entry.pauses.delete('focus');
    }
    startVisible();
    publish();
  }
  function clear() {
    entries.forEach(cancelTimer);
    entries = [];
    announcement = null;
    politeAnnouncement = null;
    urgentAnnouncement = null;
    deferredPolite = null;
    deferredUrgent = null;
    publish();
  }
  return { subscribe: state.subscribe, show, upsert, dismiss, dismissKey, setPaused, setPageHidden, releaseInteractionPauses, clear };
}

export const toasts = createToastStore();
