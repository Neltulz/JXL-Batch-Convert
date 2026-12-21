import { afterEach, expect, it, vi } from 'vitest';
import { flushSync } from 'svelte';
import ConversionLog from '../../src/renderer/src/components/ConversionLog.svelte';
import { AppController } from '../../src/renderer/src/lib/controller.svelte';
import { cleanup, clickDialogButton, installPopoverStub, keyboard, render } from './helpers';

afterEach(async () => {
  await cleanup();
  Reflect.deleteProperty(window, 'desktop');
});

function results(count: number) {
  return Object.fromEntries(Array.from({ length: count }, (_, id) => [
    'f' + id,
    { name: 'image-' + id + '.jpg', status: 'success' as const, inputBytes: 100, outputBytes: 50 }
  ]));
}

function scrollTo(viewport: HTMLElement, top: number): void {
  flushSync(() => {
    viewport.scrollTop = top;
    viewport.dispatchEvent(new Event('scroll'));
  });
}
function expandConverted(root: HTMLElement): void {
  flushSync(() => root.querySelector<HTMLButtonElement>('[aria-label="Expand Successfully converted"]')!.click());
}

it('keeps cleared results hidden when the sidebar is mounted again', () => {
  const model = new AppController();
  model.results = results(1);
  const first = render(ConversionLog, { model });
  const clear = [...first.querySelectorAll('button')].find((button) => button.textContent?.trim() === 'Clear log')!;
  flushSync(() => clear.click());
  clickDialogButton(first, 'Clear log');
  const second = render(ConversionLog, { model });
  expect(second.querySelector('.entries')?.textContent).not.toContain('image-0.jpg');
  expect(model.results.f0).toBeDefined();
});

it('shows a small nonzero saving without rounding it to zero', () => {
  const model = new AppController();
  model.results = { a: { name: 'a.jpg', status: 'success', inputBytes: 10000, outputBytes: 9999 } };
  const root = render(ConversionLog, { model });
  expandConverted(root);
  expect(root.textContent).toContain('<0.1%');
});

it('shows conversion counts and numbers each file when expanded', () => {
  const model = new AppController();
  model.results = results(202);
  model.total = 202;
  model.sessionBatchIds = Object.keys(model.results);
  const root = render(ConversionLog, { model });
  const viewport = root.querySelector<HTMLElement>('.entries')!;
  expect(viewport.textContent).toContain('Successfully converted');
  expect(viewport.textContent).toContain('202/202');
  expect(viewport.textContent).not.toContain('image-0.jpg');
  expandConverted(root);
  expect(viewport.querySelector('[aria-posinset="2"]')?.textContent).toContain('1/202');
  expect(viewport.querySelector('[aria-posinset="3"]')?.textContent).toContain('2/202');
  scrollTo(viewport, parseFloat(viewport.querySelector('ul')!.style.height) - 360);
  expect(viewport.querySelector('[aria-posinset="203"]')?.textContent).toContain('202/202');
  expect(viewport.querySelector('[aria-posinset="203"]')?.textContent).toContain('image-201.jpg');
  expect(viewport.querySelector('[aria-label="Show output for image-201.jpg"]')).not.toBeNull();
});

it('groups conversions whose original moves need review and retains the warning details', () => {
  const model = new AppController();
  model.total = 2;
  model.sessionBatchIds = ['a', 'b'];
  const context = { batchId: 7, sessionSequence: 1 };
  model.handleConversion({ type: 'started', total: 2, ...context });
  for (const id of model.sessionBatchIds) {
    model.handleConversion({ type: 'file', fileId: id, name: `${id}.png`, status: 'success', message: 'Converted', outputPath: `C:\\out\\${id}.jxl`, ...context });
    model.handleConversion({ type: 'original-action-result', fileId: id, sourcePath: `C:\\in\\${id}.png`, outputPath: `C:\\out\\${id}.jxl`, status: 'uncertain', message: 'Protected move requires review: Move completed but catalog update requires review', canMove: false, ...context });
  }
  const root = render(ConversionLog, { model });
  const heading = root.querySelector<HTMLButtonElement>('[aria-label="Expand Converted · originals need review"]')!;
  expect(heading).not.toBeNull();
  expect(heading.closest('.action-heading')?.textContent).toContain('2/2');
  flushSync(() => heading.click());
  expect(root.textContent).toContain('a.png');
  expect(root.textContent).toContain('Move completed but catalog update requires review');
});

it('pins the expanded group heading while its files scroll and returns to it on collapse', () => {
  const model = new AppController();
  model.results = results(100);
  model.total = 100;
  model.sessionBatchIds = Object.keys(model.results);
  model.logs = [{ id: 1, level: 'info', message: 'After group' }];
  const root = render(ConversionLog, { model });
  const viewport = root.querySelector<HTMLElement>('.entries')!;
  scrollTo(viewport, 0);
  expandConverted(root);
  scrollTo(viewport, 24 + 45 * 38);
  const pinned = viewport.querySelector<HTMLElement>('li.sticky')!;
  expect(pinned.textContent).toContain('Successfully converted');
  expect(parseFloat(pinned.style.top)).toBe(viewport.scrollTop);
  expect(viewport.querySelectorAll('[aria-label="Collapse Successfully converted"]')).toHaveLength(1);
  flushSync(() => pinned.querySelector<HTMLButtonElement>('[aria-label="Collapse Successfully converted"]')!.click());
  expect(viewport.querySelector('li.sticky')).toBeNull();
  expect(viewport.scrollTop).toBe(0);
  expect(viewport.textContent).toContain('100/100');
});

it('stops pinning a group after scrolling beyond its expanded files', () => {
  const model = new AppController();
  model.results = results(20);
  model.total = 20;
  model.sessionBatchIds = Object.keys(model.results);
  model.logs = Array.from({ length: 20 }, (_, id) => ({ id, level: 'info', message: `Later ${id}` }));
  const root = render(ConversionLog, { model });
  const viewport = root.querySelector<HTMLElement>('.entries')!;
  scrollTo(viewport, 0);
  expandConverted(root);
  scrollTo(viewport, 24 + 20 * 38 + 20);
  expect(viewport.querySelector('li.sticky')).toBeNull();
});

it('keeps an explicitly expanded conversion group open while the batch completes', () => {
  const model = new AppController();
  model.running = true;
  model.sessionBatchIds = ['a', 'b', 'c'];
  model.handleConversion({ type: 'started', total: 3 });
  model.handleConversion({ type: 'file', fileId: 'a', name: 'a.png', status: 'success', message: 'Converted' });
  model.handleConversion({ type: 'file', fileId: 'b', name: 'b.png', status: 'success', message: 'Converted' });
  const root = render(ConversionLog, { model });
  expect(root.querySelector('[aria-label="Expand Successfully converted"]')).not.toBeNull();
  expandConverted(root);
  expect(root.textContent).toContain('a.png');
  flushSync(() => model.handleConversion({ type: 'file', fileId: 'c', name: 'c.png', status: 'success', message: 'Converted' }));
  expect(root.textContent).toContain('3/3');
  expect(root.textContent).toContain('c.png');
  flushSync(() => { model.running = false; });
  expect(root.querySelector('[aria-label="Collapse Successfully converted"]')).not.toBeNull();
  expect(root.textContent).toContain('b.png');
});

it('keeps a conversion group collapsed as entries arrive and after completion', () => {
  const model = new AppController();
  model.running = true;
  model.sessionBatchIds = ['a', 'b'];
  model.handleConversion({ type: 'started', total: 2 });
  model.handleConversion({ type: 'file', fileId: 'a', name: 'a.png', status: 'success', message: 'Converted' });
  const root = render(ConversionLog, { model });
  flushSync(() => model.handleConversion({ type: 'file', fileId: 'b', name: 'b.png', status: 'success', message: 'Converted' }));
  flushSync(() => { model.running = false; });
  expect(root.querySelector('[aria-label="Expand Successfully converted"]')).not.toBeNull();
  expect(root.querySelector('.entries')?.textContent).toContain('2/2');
  expect(root.querySelector('.entries')?.textContent).not.toContain('a.png');
});

it('virtualizes long logs and result lists and can reach both ends of the combined list', () => {
  const model = new AppController();
  model.logs = Array.from({ length: 2500 }, (_, id) => ({ id, level: 'info', message: 'Log ' + id }));
  model.results = results(2487);
  const root = render(ConversionLog, { model });
  const viewport = root.querySelector<HTMLElement>('.entries')!;
  expect(viewport.querySelectorAll('li').length).toBeLessThan(30);
  expect(viewport.querySelector('[aria-posinset="2501"]')?.textContent).toContain('Log 2499');

  scrollTo(viewport, 0);
  expect(viewport.querySelector('[aria-posinset="1"]')?.textContent).toContain('2,487/?');
  expandConverted(root);
  expect(viewport.querySelector('[aria-posinset="2"]')?.textContent).toContain('image-0.jpg');
  expect(viewport.querySelector('[aria-posinset="4988"]')).toBeNull();

  scrollTo(viewport, 24 + 2486 * 38);
  expect(viewport.querySelector('[aria-posinset="2488"]')?.textContent).toContain('image-2486.jpg');
  expect(viewport.querySelector('[aria-posinset="2489"]')?.textContent).toContain('Log 0');
  expect(viewport.querySelectorAll('li').length).toBeLessThan(30);
  expect(Object.keys(model.results)).toHaveLength(2487);
  expect(model.logs).toHaveLength(2500);
});

it('keeps the visible row when logs arrive and follows updates at the bottom', () => {
  const model = new AppController();
  model.logs = [{ id: 1, level: 'info', message: 'Starting' }];
  model.results = results(100);
  const root = render(ConversionLog, { model });
  const viewport = root.querySelector<HTMLElement>('.entries')!;
  scrollTo(viewport, 0);
  expandConverted(root);
  const rowHeight = 38;
  const list = viewport.querySelector('ul')!;

  scrollTo(viewport, 24 + 40 * rowHeight);
  flushSync(() => model.logs.push({ id: 2, level: 'info', message: 'Another log' }));
  expect(viewport.scrollTop).toBe(24 + 40 * rowHeight);
  expect(viewport.querySelector('[aria-posinset="42"]')?.textContent).toContain('image-40.jpg');

  scrollTo(viewport, parseFloat(list.style.height) - 360);
  const before = viewport.scrollTop;
  flushSync(() => {
    model.results = { ...model.results, next: { name: 'new.jpg', status: 'success' } };
  });
  expect(viewport.scrollTop).toBe(before + rowHeight);
  expect(viewport.querySelector('[aria-posinset="104"]')?.textContent).toContain('Another log');
});

it('keeps a newer warning after its conversion result in activity order', () => {
  const model = new AppController();
  model.handleConversion({ type: 'file', fileId: 'a', name: 'a.jpg', status: 'success', message: 'Converted', outputPath: 'C:\\out.jxl' });
  model.handleConversion({ type: 'warning', name: 'a.jpg', message: 'Original could not be moved' });
  const root = render(ConversionLog, { model });
  expandConverted(root);
  const entries = [...root.querySelectorAll('.entries li')];
  expect(entries).toHaveLength(3);
  expect(entries[1].textContent).toContain('a.jpg');
  const reveal = entries[1].querySelector<HTMLButtonElement>('[aria-label="Show output for a.jpg"]')!;
  expect(reveal).not.toBeNull();
  expect(reveal.classList.contains('variant-ghost')).toBe(true);
  expect(reveal.textContent?.trim()).toBe('');
  expect(entries[2].textContent).toContain('Original could not be moved');
});

it('groups consecutive source-check updates without changing the recorded log', () => {
  const model = new AppController();
  model.logs = [
    { id: 1, level: 'info', message: 'Checking source files and planning output paths (3 files).' },
    { id: 2, level: 'info', message: 'Checked 1 of 3 source files.' },
    { id: 3, level: 'info', message: 'Checked 2 of 3 source files.' },
    { id: 4, level: 'info', message: 'Checked 3 of 3 source files.' },
    { id: 5, level: 'warning', message: 'Needs attention' }
  ];
  const root = render(ConversionLog, { model });
  const entries = [...root.querySelectorAll('.entries li')];
  expect(entries).toHaveLength(2);
  expect(entries[0].textContent).toContain('Checked 3 of 3 source files.');
  expect(entries[1].textContent).toContain('Needs attention');
  expect(model.logs).toHaveLength(5);
});

it('shows related original actions collapsed by default with numbered files on expansion', () => {
  const model = new AppController();
  model.logs = [
    { id: 1, level: 'info', message: 'a.png: Protected original moved.', batchId: 1, batchTotal: 2 },
    { id: 2, level: 'info', message: 'b.png: Protected original moved.', batchId: 1, batchTotal: 2 },
    { id: 3, level: 'warning', message: 'c.png: Move needs review.' }
  ];
  const root = render(ConversionLog, { model });
  let entries = [...root.querySelectorAll<HTMLElement>('.entries li')];
  expect(entries).toHaveLength(2);
  expect(entries[0].textContent).toContain('Protected originals moved');
  expect(entries[0].textContent).toContain('2/2');
  expect(entries[1].textContent).toContain('Move needs review');
  const toggle = root.querySelector<HTMLButtonElement>('[aria-label="Expand Protected originals moved"]')!;
  expect(toggle.getAttribute('aria-expanded')).toBe('false');
  flushSync(() => toggle.click());
  entries = [...root.querySelectorAll<HTMLElement>('.entries li')];
  expect(entries).toHaveLength(4);
  expect(entries[1].textContent).toContain('1/2');
  expect(entries[1].textContent).toContain('a.png');
  expect(entries[2].textContent).toContain('2/2');
  expect(entries[2].textContent).toContain('b.png');
  expect(parseFloat(entries[1].style.height)).toBeLessThan(parseFloat(entries[3].style.height));
  flushSync(() => root.querySelector<HTMLButtonElement>('[aria-label="Collapse Protected originals moved"]')!.click());
  expect(root.querySelectorAll('.entries li')).toHaveLength(2);
  expect(model.logs).toHaveLength(3);
});

it('uses the queued batch size for an incomplete original-action group', () => {
  const model = new AppController();
  model.logs = Array.from({ length: 54 }, (_, id) => ({
    id, level: 'info', message: `image-${id}.png: Protected original moved.`, batchId: 7, batchTotal: 202
  }));
  const root = render(ConversionLog, { model });
  const viewport = root.querySelector<HTMLElement>('.entries')!;
  expect(viewport.textContent).toContain('54/202');
  flushSync(() => root.querySelector<HTMLButtonElement>('[aria-label="Expand Protected originals moved"]')!.click());
  expect(viewport.querySelector('[aria-posinset="2"]')?.textContent).toContain('1/202');
  scrollTo(viewport, 24 + 53 * 24);
  expect(viewport.querySelector('[aria-posinset="55"]')?.textContent).toContain('54/202');
  expect(viewport.querySelector('li.sticky')?.textContent).toContain('Protected originals moved');
});

it('keeps the current log position when a visible action group is collapsed or expanded', () => {
  const model = new AppController();
  model.logs = [
    ...Array.from({ length: 30 }, (_, id) => ({ id, level: 'info', message: `Earlier ${id}` })),
    ...Array.from({ length: 12 }, (_, id) => ({ id: 30 + id, level: 'info', message: `file-${id}.png: Original moved.` })),
    ...Array.from({ length: 30 }, (_, id) => ({ id: 42 + id, level: 'info', message: `Later ${id}` }))
  ];
  const root = render(ConversionLog, { model });
  const viewport = root.querySelector<HTMLElement>('.entries')!;
  const standardHeight = 38;
  scrollTo(viewport, 30 * standardHeight);
  const before = viewport.scrollTop;
  flushSync(() => root.querySelector<HTMLButtonElement>('[aria-label="Expand Originals moved"]')!.click());
  expect(viewport.scrollTop).toBe(before);
  flushSync(() => root.querySelector<HTMLButtonElement>('[aria-label="Collapse Originals moved"]')!.click());
  expect(viewport.scrollTop).toBe(before);
});

it('keeps review and reveal actions available through the failure switch', () => {
  const model = new AppController();
  model.files = [
    { id: 'issue', name: 'issue.iff', path: 'C:\\issue.iff', directory: 'C:\\', extension: '.iff', size: 1 }
  ];
  model.results = {
    issue: { name: 'issue.iff', status: 'needs-review', message: 'Choose color' },
    ...results(70)
  };
  const review = vi.spyOn(model, 'openSourceReview');
  const reveal = vi.fn().mockResolvedValue(undefined);
  Object.defineProperty(window, 'desktop', { configurable: true, value: { revealOutput: reveal } });
  const root = render(ConversionLog, { model });
  const filter = root.querySelector<HTMLButtonElement>('[role="switch"]')!;
  const button = (text: string) =>
    [...root.querySelectorAll<HTMLButtonElement>('button')].find(
      (node) => node.textContent?.trim() === text
    )!;

  expect(filter.getAttribute('aria-checked')).toBe('false');
  flushSync(() => filter.click());
  expect(filter.getAttribute('aria-checked')).toBe('true');
  expect(root.textContent).toContain('issue.iff');
  flushSync(() => button('Review source…').click());
  expect(review).toHaveBeenCalledWith('issue');
  flushSync(() => filter.click());
  expandConverted(root);
  flushSync(() => root.querySelector<HTMLButtonElement>('[aria-label^="Show output for "]')!.click());
  expect(reveal).toHaveBeenCalled();
  flushSync(() => button('Clear log').click());
  clickDialogButton(root, 'Clear log');
  expect(root.querySelectorAll('.entries li')).toHaveLength(0);
  expect(Object.keys(model.results)).toHaveLength(71);
});

it('retains warnings, failures and blocked originals independently of the copy filter', () => {
  const model = new AppController();
  model.logs = [
    { id: 1, level: 'warn', message: 'Legacy warning' },
    { id: 2, level: 'info', message: 'Routine message' }
  ];
  model.results = {
    bad: { name: 'broken.png', status: 'error', message: 'Decoder failed' },
    protected: {
      name: 'photo.jpg',
      status: 'success',
      inputBytes: 3,
      outputBytes: 2,
      original: {
        id: 'r', fileId: 'protected', sourcePath: 'photo.jpg', outputPath: 'photo.jxl',
        status: 'blocked', reasons: [], message: 'Original is locked'
      }
    }
  };
  const root = render(ConversionLog, { model });
  const filter = root.querySelector<HTMLButtonElement>('[role="switch"]')!;
  const copyFilter = root.querySelector<HTMLInputElement>('.copy-filter input')!;
  expect(copyFilter.checked).toBe(true);
  flushSync(() => filter.click());
  expect(root.querySelector('.entries')?.textContent).not.toContain('Routine message');
  expect(root.querySelector('.entries')?.textContent).toContain('Legacy warning');
  expect(root.textContent).toContain('Decoder failed');
  flushSync(() => root.querySelector<HTMLButtonElement>('[aria-label="Expand Converted · originals need review"]')!.click());
  expect(root.textContent).toContain('Original is locked');
  expect(copyFilter.checked).toBe(true);
  flushSync(() => copyFilter.click());
  expect(filter.getAttribute('aria-checked')).toBe('true');
});

it('makes full warning details and available file paths reachable by keyboard', () => {
  const restorePopover = installPopoverStub();
  try {
    const model = new AppController();
    model.logs = [{ id: 1, level: 'warning', message: 'photo.jpg: Original move failed.\nSource: C:\\in\\photo.jpg\nOutput: C:\\out\\photo.jxl' }];
    const root = render(ConversionLog, { model });
    const info = root.querySelector<HTMLElement>('[aria-label="Warning details for photo.jpg"]')!;
    expect(info.tabIndex).toBe(0);
    info.focus();
    const tooltip = document.querySelector('[role="tooltip"]')!;
    expect(tooltip.textContent).toContain('Original move failed.');
    expect(tooltip.querySelector('dl')?.textContent).toContain('InputC:\\in\\photo.jpg');
    expect(tooltip.querySelector('dl')?.textContent).toContain('OutputC:\\out\\photo.jxl');
    expect(info.getAttribute('aria-describedby')).toBe(tooltip.id);
    info.blur();
  } finally {
    restorePopover();
  }
});

it('adds known paths to a warning without guessing when filenames are ambiguous', () => {
  const restorePopover = installPopoverStub();
  try {
    const model = new AppController();
    model.files = [{ id: 'photo', name: 'photo.jpg', path: 'C:\\in\\photo.jpg', directory: 'C:\\in', extension: '.jpg', size: 12 }];
    model.logs = [{ id: 1, level: 'warning', message: 'photo.jpg: Metadata needs review' }];
    model.results = { photo: { name: 'photo.jpg', status: 'success', outputPath: 'C:\\out\\photo.jxl' } };
    const root = render(ConversionLog, { model });
    const info = root.querySelector<HTMLElement>('[aria-label="Warning details for photo.jpg"]')!;
    info.focus();
    expect(document.querySelector('[role="tooltip"] dl')?.textContent).toContain('InputC:\\in\\photo.jpg');
    expect(document.querySelector('[role="tooltip"] dl')?.textContent).toContain('OutputC:\\out\\photo.jxl');
    info.blur();
  } finally {
    restorePopover();
  }
});

it('shows the latest terminal outcome once and retains earlier outcomes and independent warnings', () => {
  const model = new AppController();
  const file = { fileId: 'photo', name: 'photo.jpg', sourcePath: 'C:\\in\\photo.jpg' };
  model.handleConversion({ type: 'file', ...file, status: 'error', message: 'First attempt failed' });
  model.handleConversion({ type: 'warning', ...file, message: 'Original has metadata' });
  model.handleConversion({
    type: 'file', ...file, status: 'success', message: 'Converted',
    inputBytes: 100, outputBytes: 50, outputPath: 'C:\\out\\photo.jxl'
  });
  const root = render(ConversionLog, { model });
  expandConverted(root);
  const rows = [...root.querySelectorAll<HTMLElement>('.entries li')];
  expect(rows).toHaveLength(4);
  expect(rows.map((row) => row.dataset.key?.startsWith('log-'))).toEqual([true, true, false, false]);
  expect(rows[0].textContent).toContain('First attempt failed');
  expect(rows[1].textContent).toContain('Original has metadata');
  expect(rows[3].textContent).toContain('Saved 50 B');
  expect(model.logs).toHaveLength(3);
});

it('moves keyboard focus through the edge of the rendered window', async () => {
  const restorePopover = installPopoverStub();
  try {
    const model = new AppController();
    model.logs = Array.from({ length: 100 }, (_, id) => ({ id, level: 'warning', message: 'Log ' + id }));
    const root = render(ConversionLog, { model });
    const viewport = root.querySelector<HTMLElement>('.entries')!;
    scrollTo(viewport, 0);
    const lastVisible = viewport.querySelector('li:last-child')!;
    const position = Number(lastVisible.getAttribute('aria-posinset'));
    const trigger = lastVisible.querySelector<HTMLElement>('[tabindex="0"]')!;
    trigger.focus();
    keyboard(trigger, 'Tab');
    await vi.waitFor(() =>
      expect(document.activeElement?.closest('li')?.getAttribute('aria-posinset')).toBe(String(position + 1))
    );
    (document.activeElement as HTMLElement)?.blur();
  } finally {
    restorePopover();
  }
});

it('pins expanded move warnings and keeps the queued total and retry controls', () => {
  const model = new AppController();
  model.logs = Array.from({ length: 50 }, (_, id) => ({
    id, batchId: 3, batchTotal: 202, level: 'warning', moveRetryId: String(id),
    message: `${id}.png: Protected move requires review: locked`
  }));
  const retry = { id: '0', sourcePath: '0.png', outputPath: '0.jxl', fileId: '0',
    status: 'blocked' as const, retryAction: 'move' as const, message: 'Blocked', reasons: [] };
  model.sessionOriginalReviews = { '0': { review: retry, canMove: false } };
  const root = render(ConversionLog, { model });
  const viewport = root.querySelector<HTMLElement>('.entries')!;
  const toggle = viewport.querySelector<HTMLButtonElement>('[aria-label="Expand Protected move requires review: locked"]')!;
  expect(toggle.closest('li')?.textContent).toContain('50/202');
  expect(viewport.querySelector('.log-entry')).toBeNull();
  flushSync(() => toggle.click());
  expect(viewport.querySelector('.log-entry')?.textContent).toContain('1/202');
  expect(viewport.querySelector('.log-entry')?.textContent).toContain('locked');
  expect(viewport.querySelector('[aria-label="Retry moving 0.png"]')).not.toBeNull();
  scrollTo(viewport, 850);
  expect(viewport.querySelector('li.sticky')?.textContent).toContain('50/202');
  flushSync(() => toggle.click());
  expect(viewport.querySelector('.log-entry')).toBeNull();
});
