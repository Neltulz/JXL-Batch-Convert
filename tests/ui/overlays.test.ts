import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { flushSync } from 'svelte';
import {
  Dialog,
  Drawer,
  ConfirmDialog,
  Popover,
  Tooltip
} from '../../src/renderer/src/components/ui/overlays';
import { cleanup, installPopoverStub, keyboard, render, text } from './helpers';
import { hideTooltip } from '../../src/renderer/src/components/ui/overlays/no-lag-tooltip';
let restorePopover: () => void;
beforeEach(() => {
  restorePopover = installPopoverStub();
});
afterEach(async () => {
  await cleanup();
  hideTooltip(undefined, true);
  restorePopover();
  vi.useRealTimers();
  vi.restoreAllMocks();
});

it.each(['dialog', 'drawer'] as const)('does not show the close tooltip when a %s opens or reopens', (kind) => {
  vi.useFakeTimers();
  const showModal = HTMLDialogElement.prototype.showModal;
  vi.spyOn(HTMLDialogElement.prototype, 'showModal').mockImplementation(function (this: HTMLDialogElement) {
    showModal.call(this);
    // Happy DOM does not implement the browser's dialog focusing steps.
    this.querySelector<HTMLElement>('[autofocus]')?.focus();
  });
  const root = kind === 'dialog'
    ? render(Dialog, { title: 'Details', open: true, children: text('Information') })
    : render(Drawer, { title: 'Details', open: true, children: text('Information') });
  const dialog = root.querySelector('dialog')!;
  const heading = root.querySelector('h2')!;
  const close = root.querySelector<HTMLButtonElement>('header button')!;
  expect(document.activeElement).toBe(heading);
  expect(close.hasAttribute('aria-describedby')).toBe(false);
  expect(document.getElementById('shared-no-lag-tooltip')?.textContent ?? '').not.toContain('Close');

  // Keyboard focus and pointer hover still provide the close-button tooltip.
  flushSync(() => close.focus());
  expect(close.getAttribute('aria-describedby')).toContain('shared-no-lag-tooltip');
  flushSync(() => heading.focus());
  const hover = new Event('pointerenter');
  Object.defineProperties(hover, { pointerType: { value: 'mouse' }, clientX: { value: 20 }, clientY: { value: 20 } });
  flushSync(() => close.dispatchEvent(hover));
  vi.advanceTimersByTime(120);
  expect(close.getAttribute('aria-describedby')).toContain('shared-no-lag-tooltip');
  flushSync(() => { close.dispatchEvent(new Event('pointerleave')); dialog.close(); });
  hideTooltip(undefined, true);
  flushSync(() => dialog.showModal());
  expect(document.activeElement).toBe(heading);
  expect(close.hasAttribute('aria-describedby')).toBe(false);
});
it('opens a native dialog, returns its result and restores focus on close', () => {
  const opener = document.createElement('button');
  document.body.append(opener);
  opener.focus();
  const closed = vi.fn();
  const root = render(Dialog, {
    title: 'Details',
    open: true,
    children: text('Information'),
    onclose: closed
  });
  const dialog = root.querySelector('dialog')!;
  expect(dialog.open).toBe(true);
  expect(dialog.getAttribute('aria-labelledby')).toBe(root.querySelector('h2')!.id);
  flushSync(() => dialog.close('done'));
  expect(closed).toHaveBeenCalledWith('done');
  expect(document.activeElement).toBe(opener);
});
it('does not allow Escape cancellation when a dialog is not dismissible', () => {
  const root = render(Dialog, {
    title: 'Required',
    open: true,
    dismissible: false,
    children: text('Please wait')
  });
  const event = new Event('cancel', { cancelable: true });
  root.querySelector('dialog')!.dispatchEvent(event);
  expect(event.defaultPrevented).toBe(true);
  expect(root.querySelector('button')).toBeNull();
});
it('composes confirmation and cancellation through the same native dialog', () => {
  const confirm = vi.fn();
  const cancel = vi.fn();
  const root = render(ConfirmDialog, {
    open: true,
    message: 'Continue?',
    confirmLabel: 'Proceed',
    onconfirm: confirm,
    oncancel: cancel
  });
  const button = [...root.querySelectorAll('button')].find((button) =>
    button.textContent?.includes('Proceed')
  )!;
  flushSync(() => button.click());
  expect(confirm).toHaveBeenCalledOnce();
  expect(cancel).not.toHaveBeenCalled();
});
it('dismisses a popover on Escape with focus restoration and on outside click without stealing focus', () => {
  const root = render(Popover, { label: 'Options', children: text('Popover content') });
  const trigger = root.querySelector('button')!;
  flushSync(() => trigger.click());
  const popover = root.querySelector('[popover]') as HTMLElement;
  expect(popover.dataset.testOpen).toBe('true');
  expect(trigger.getAttribute('aria-expanded')).toBe('true');
  keyboard(document.body, 'Escape');
  expect(popover.dataset.testOpen).toBeUndefined();
  expect(document.activeElement).toBe(trigger);
  flushSync(() => trigger.click());
  const outside = document.createElement('button');
  document.body.append(outside);
  outside.focus();
  flushSync(() => outside.dispatchEvent(new PointerEvent('pointerdown', { bubbles: true })));
  expect(popover.dataset.testOpen).toBeUndefined();
  expect(document.activeElement).toBe(outside);
});
it('shows tooltip descriptions on focus and cleans them up on blur and unmount', () => {
  const root = render(Tooltip, { text: 'Extra information', children: text('Trigger') });
  const host = root.querySelector('[role="group"]')!;
  const button = document.createElement('button');
  button.setAttribute('aria-describedby', 'existing-help');
  host.prepend(button);
  flushSync(() => button.focus());
  const tooltip = root.querySelector('[role="tooltip"]') as HTMLElement;
  expect(button.getAttribute('aria-describedby')).toBe(`existing-help ${tooltip.id}`);
  expect(tooltip.dataset.testOpen).toBe('true');
  flushSync(() => button.blur());
  expect(button.getAttribute('aria-describedby')).toBe('existing-help');
  expect(tooltip.dataset.testOpen).toBeUndefined();
});
