import { afterEach, expect, it, vi } from 'vitest';
import { flushSync } from 'svelte';
import LogSidebar from '../../src/renderer/src/components/LogSidebar.svelte';
import { AppController } from '../../src/renderer/src/lib/controller.svelte';
import type { LogHistoryEntry } from '../../src/renderer/src/lib/log-history';
import { cleanup, clickDialogButton, keyboard, render } from './helpers';

afterEach(async () => {
  await cleanup();
  localStorage.removeItem('jxl-batch-convert.log-history-navigation-width');
  localStorage.removeItem('jxl-batch-convert.log-history-navigation-height');
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

it('stacks navigation in narrow sidebars and persists its height independently of width', async () => {
  const observers: { target?: Element; notify: () => void }[] = [];
  vi.stubGlobal('ResizeObserver', class {
    target?: Element;
    notify: () => void;
    constructor(callback: ResizeObserverCallback) {
      this.notify = () => callback([], this as unknown as ResizeObserver);
      observers.push(this);
    }
    observe(target: Element) { this.target = target; }
    disconnect() {}
  });
  const model = new AppController();
  setHistory(model, [record('narrow', 2)]);
  let root = render(LogSidebar, { model });
  flushSync(() => root.querySelector<HTMLButtonElement>('#conversion-sidebar-history-tab')!.click());
  const changeSize = (width: number, height: number) => {
    const section = root.querySelector<HTMLElement>('section.history')!;
    Object.defineProperties(section, { clientWidth: { configurable: true, value: width }, clientHeight: { configurable: true, value: height } });
    flushSync(() => observers.find((observer) => observer.target === section)!.notify());
  };
  changeSize(400, 500);
  let divider = root.querySelector<HTMLElement>('[aria-label="Resize log history navigation"]')!;
  expect(divider.getAttribute('aria-orientation')).toBe('horizontal');
  expect(divider.getAttribute('aria-valuemin')).toBe('120');
  expect(divider.getAttribute('aria-valuenow')).toBe('150');
  keyboard(divider, 'ArrowDown', { shiftKey: true });
  expect(divider.getAttribute('aria-valuenow')).toBe('182');
  changeSize(800, 500);
  divider = root.querySelector<HTMLElement>('[aria-label="Resize log history navigation"]')!;
  expect(divider.getAttribute('aria-orientation')).toBe('vertical');
  expect(divider.getAttribute('aria-valuenow')).toBe('180');
  await cleanup();
  root = render(LogSidebar, { model });
  flushSync(() => root.querySelector<HTMLButtonElement>('#conversion-sidebar-history-tab')!.click());
  changeSize(400, 500);
  expect(root.querySelector('[aria-label="Resize log history navigation"]')?.getAttribute('aria-valuenow')).toBe('182');
});

const record = (id: string, count: number): LogHistoryEntry => ({
  id, startedAt: 1730000000000, total: count, sessionBatchId: 1,
  sessionBatchIds: ['a', 'b'], files: [],
  logs: [
    { id: 1, level: 'info', message: 'Started batch: 2 files.' },
    { id: 2, level: 'success', message: 'a.png: Converted', fileResultId: 'a', batchId: 1, batchTotal: 2 },
    { id: 3, level: 'success', message: 'b.png: Converted', fileResultId: 'b', batchId: 1, batchTotal: 2 },
    { id: 4, level: 'warning', message: 'a.png: Original needs review' }
  ],
  results: { a: { name: 'a.png', status: 'success', message: 'Converted', inputBytes: 100, outputBytes: 50 }, b: { name: 'b.png', status: 'success', message: 'Converted', inputBytes: 100, outputBytes: 50 } },
  summary: { succeeded: count, failed: 0, needsReview: 0, skipped: 0, cancelled: false, inputBytes: 100, outputBytes: 50, elapsedMs: 1500 }
});
function setHistory(model: AppController, history: LogHistoryEntry[]): void {
  (model as unknown as { journal: { history: LogHistoryEntry[] } }).journal.history = history;
}

it('shows saved batches, grouped logs, and the archived batch summary', () => {
  const model = new AppController();
  setHistory(model, [record('one', 2), record('two', 1)]);
  const root = render(LogSidebar, { model });
  const tab = root.querySelector<HTMLButtonElement>('#conversion-sidebar-history-tab')!;
  expect(tab.getAttribute('aria-label')).toBe('Log History, 2');
  flushSync(() => tab.click());
  expect(root.querySelector('#conversion-sidebar-history-panel')?.textContent).toContain('Batch complete');
  expect(root.textContent).toContain('Original needs review');
  expect(root.textContent).toContain('2/2');
  const expand = root.querySelector<HTMLButtonElement>('[aria-label="Expand Successfully converted"]')!;
  flushSync(() => expand.click());
  expect(root.textContent).toContain('a.png');
  expect(root.textContent).toContain('1/2');
  expect(root.textContent).toContain('Saved 50 B (50%) · 100 B → 50 B');
  expect(root.querySelector('[aria-label^="Retry moving"]')).toBeNull();
  const items = root.querySelectorAll<HTMLButtonElement>('nav[aria-label="Saved conversion logs"] .nav-list button');
  flushSync(() => items[1].click());
  expect(items[1].getAttribute('aria-current')).toBe('true');
  expect(root.querySelector('.summary dd')?.textContent?.trim()).toBe('1');
});

it('confirms deletion and preserves a resized navigation width on remount', async () => {
  const model = new AppController();
  setHistory(model, [record('one', 2), record('two', 1)]);
  const remove = vi.spyOn(model, 'deleteLogHistory').mockImplementation((id) => { setHistory(model, model.logHistory.filter(item => item.id !== id)); });
  const clear = vi.spyOn(model, 'clearLogHistory').mockImplementation(() => { setHistory(model, []); });
  let root = render(LogSidebar, { model });
  flushSync(() => root.querySelector<HTMLButtonElement>('#conversion-sidebar-history-tab')!.click());
  const divider = root.querySelector<HTMLElement>('[aria-label="Resize log history navigation"]')!;
  expect(divider.getAttribute('aria-valuenow')).toBe('180');
  keyboard(divider, 'ArrowRight', { shiftKey: true });
  expect(divider.getAttribute('aria-valuenow')).toBe('212');
  const button = (label: string) => [...root.querySelectorAll<HTMLButtonElement>('button')].find(item => item.textContent?.trim() === label)!;
  flushSync(() => button('Delete log').click());
  expect(remove).not.toHaveBeenCalled();
  clickDialogButton(root, 'Delete log');
  expect(remove).toHaveBeenCalledWith('one');
  flushSync(() => button('Delete all').click());
  clickDialogButton(root, 'Delete all logs');
  expect(clear).toHaveBeenCalledOnce();
  await cleanup();
  root = render(LogSidebar, { model });
  flushSync(() => root.querySelector<HTMLButtonElement>('#conversion-sidebar-history-tab')!.click());
  expect(root.querySelector('[aria-label="Resize log history navigation"]')?.getAttribute('aria-valuenow')).toBe('212');
  expect(root.textContent).toContain('No saved logs yet');
});

it('does not delete a log added while the delete-all confirmation is open', () => {
  const model = new AppController();
  setHistory(model, [record('one', 2)]);
  const clear = vi.spyOn(model, 'clearLogHistory');
  const root = render(LogSidebar, { model });
  flushSync(() => root.querySelector<HTMLButtonElement>('#conversion-sidebar-history-tab')!.click());
  const button = [...root.querySelectorAll<HTMLButtonElement>('button')].find(item => item.textContent?.trim() === 'Delete all')!;
  flushSync(() => button.click());
  flushSync(() => setHistory(model, [record('new', 2), ...model.logHistory]));
  clickDialogButton(root, 'Delete all logs');
  expect(clear).not.toHaveBeenCalled();
  expect(model.logHistory.map(item => item.id)).toEqual(['new', 'one']);
});
