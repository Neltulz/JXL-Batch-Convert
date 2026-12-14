import { afterEach, expect, it, vi } from 'vitest';
import { createRawSnippet, flushSync } from 'svelte';
import { Field, SplitPane } from '../../src/renderer/src/components/ui/layout';
import { Alert, ProgressBar, Spinner } from '../../src/renderer/src/components/ui/feedback';
import Bindings from './Bindings.svelte';
import { cleanup, keyboard, render, text } from './helpers';
afterEach(async () => {
  await cleanup();
  vi.restoreAllMocks();
});
it('keeps bound controls in sync with their parent model in both directions', () => {
  const root = render(Bindings, {});
  const input = root.querySelector('input[type="text"]')! as HTMLInputElement;
  flushSync(() => {
    input.value = 'changed';
    input.dispatchEvent(new Event('input', { bubbles: true }));
  });
  expect(root.querySelector('output')?.textContent).toContain('changed|2|false|true|a');
  flushSync(() =>
    [...root.querySelectorAll('button')]
      .find((button) => button.textContent?.includes('Reset model'))!
      .click()
  );
  expect(input.value).toBe('reset');
  expect(root.querySelector('input[type="number"]')?.getAttribute('type')).toBe('number');
  expect((root.querySelector('input[type="checkbox"]') as HTMLInputElement).indeterminate).toBe(
    true
  );
});
it('connects field labels, error text and invalid state to the control', () => {
  const children = createRawSnippet<
    [{ id: string; 'aria-describedby': string | undefined; 'aria-invalid': boolean | undefined }]
  >((get) => ({
    render: () =>
      `<input id="${get().id}" aria-describedby="${get()['aria-describedby']}" aria-invalid="${get()['aria-invalid']}" />`
  }));
  const root = render(Field, { label: 'Effort', error: 'Choose a valid effort', children });
  const input = root.querySelector('input')!;
  expect(root.querySelector('label')!.htmlFor).toBe(input.id);
  expect(root.querySelector('[role="alert"]')!.id).toBe(input.getAttribute('aria-describedby'));
  expect(input.getAttribute('aria-invalid')).toBe('true');
});
it('uses native determinate/indeterminate progress and status semantics', () => {
  const progress = render(ProgressBar, { label: 'Conversion', value: 150, max: 100 }).querySelector(
    'progress'
  )!;
  expect(progress.value).toBe(100);
  expect(progress.getAttribute('aria-label')).toBe('Conversion');
  expect(progress.getAttribute('aria-valuenow')).toBe('100');
  expect(progress.getAttribute('data-state')).toBe('loaded');
  const indeterminate = render(ProgressBar, { label: 'Working' }).querySelector('progress')!;
  expect(indeterminate.hasAttribute('value')).toBe(false);
  expect(indeterminate.hasAttribute('aria-valuenow')).toBe(false);
  expect(indeterminate.getAttribute('data-state')).toBe('indeterminate');
  expect(
    render(Spinner, { label: 'Loading codecs' })
      .querySelector('[role="status"]')!
      .getAttribute('aria-label')
  ).toBe('Loading codecs');
});
it('dismisses an alert through its callback without owning domain state', () => {
  const dismiss = vi.fn();
  const root = render(Alert, {
    title: 'Failed',
    tone: 'danger',
    children: text('Source preserved'),
    ondismiss: dismiss
  });
  expect(root.querySelector('[role="alert"]')).not.toBeNull();
  root.querySelector('button')!.click();
  expect(dismiss).toHaveBeenCalledOnce();
});
it('composes the existing resize handle and preserves pixel-based keyboard resizing', () => {
  vi.spyOn(HTMLElement.prototype, 'clientWidth', 'get').mockReturnValue(1000);
  const commit = vi.fn();
  const root = render(SplitPane, {
    first: text('First'),
    second: text('Second'),
    secondSize: 400,
    oncommit: commit
  });
  const handle = root.querySelector('[role="separator"]') as HTMLElement;
  keyboard(handle, 'ArrowLeft');
  expect(commit).toHaveBeenCalledWith(408);
  expect(handle.getAttribute('aria-valuenow')).toBe('408');
});
