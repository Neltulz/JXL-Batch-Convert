import { afterEach, expect, it } from 'vitest';
import { flushSync } from 'svelte';
import LogSidebar from '../../src/renderer/src/components/LogSidebar.svelte';
import { AppController } from '../../src/renderer/src/lib/controller.svelte';
import { cleanup, keyboard, render } from './helpers';

afterEach(cleanup);

it('switches between log and output while keeping active progress visible', () => {
  const model = new AppController();
  model.running = true;
  model.total = 2;
  for (let index = 0; index < 1000; index++) {
    const id = `file-${index}`;
    model.sessionOriginalReviews[id] = { review: { id, fileId: id, sourcePath: `C:\\${id}.png`, outputPath: `C:\\${id}.jxl`, status: 'moved', message: 'Moved', reasons: [] }, canMove: false };
  }
  model.handleConversion({ type: 'job-started', fileId: 'a', name: 'image.png', sourcePath: 'C:\\image.png', phase: 'staging' });
  const root = render(LogSidebar, { model });
  const log = root.querySelector<HTMLElement>('#conversion-sidebar-log-panel')!;
  const output = root.querySelector<HTMLElement>('#conversion-sidebar-output-panel')!;
  expect(log.hidden).toBe(false);
  expect(output.hidden).toBe(true);
  expect(output.querySelector('.original-review')).toBeNull();
  const outputTab = root.querySelector<HTMLButtonElement>('#conversion-sidebar-output-tab')!;
  flushSync(() => outputTab.click());
  expect(log.hidden).toBe(true);
  expect(output.hidden).toBe(false);
  expect(output.querySelector('.original-review')).not.toBeNull();
  expect(outputTab.getAttribute('aria-selected')).toBe('true');
  expect(root.querySelector('[aria-label="Active conversions"]')?.textContent).toContain('image.png');
});

it('shows live counts for displayed log rows and deduplicated output reviews', () => {
  const model = new AppController();
  const review = (id: string) => ({ id, fileId: id, sourcePath: `C:\\${id}.png`, outputPath: `C:\\${id}.jxl`, status: 'moved' as const, message: 'Moved', reasons: [] });
  model.logs = [{ id: 1, level: 'info', message: 'Started' }, { id: 2, level: 'warning', message: 'Warning' }];
  model.sessionOriginalReviews = { one: { review: review('one'), canMove: false } };
  model.originalReviews = [review('one'), review('two')];
  const root = render(LogSidebar, { model });
  const logTab = root.querySelector<HTMLElement>('#conversion-sidebar-log-tab')!;
  const outputTab = root.querySelector<HTMLElement>('#conversion-sidebar-output-tab')!;
  expect(logTab.getAttribute('aria-label')).toBe('Conversion log, 2');
  expect(outputTab.getAttribute('aria-label')).toBe('Output, 2');
  flushSync(() => { model.logs = []; model.originalReviews = []; });
  expect(logTab.getAttribute('aria-label')).toBe('Conversion log, 0');
  expect(outputTab.getAttribute('aria-label')).toBe('Output, 1');
  flushSync(() => outputTab.click());
  expect(root.querySelectorAll('.original-review article')).toHaveLength(1);
});

it('remembers the active conversion panel height across remounts and batches', async () => {
  localStorage.removeItem('jxl-batch-convert.active-conversion-height');
  const model = new AppController();
  model.running = true;
  let root = render(LogSidebar, { model });
  const divider = root.querySelector<HTMLElement>('[aria-label="Resize active conversions"]')!;
  expect(divider.getAttribute('aria-valuenow')).toBe('185');
  keyboard(divider, 'ArrowUp', { shiftKey: true });
  expect(root.querySelector<HTMLElement>('[aria-label="Active conversions"]')?.style.height).toBe('217px');
  flushSync(() => { model.running = false; });
  flushSync(() => { model.running = true; });
  expect(root.querySelector<HTMLElement>('[aria-label="Active conversions"]')?.style.height).toBe('217px');
  await cleanup();
  root = render(LogSidebar, { model });
  expect(root.querySelector<HTMLElement>('[aria-label="Active conversions"]')?.style.height).toBe('217px');
  localStorage.removeItem('jxl-batch-convert.active-conversion-height');
});
