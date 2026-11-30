import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { flushSync, createRawSnippet, tick } from 'svelte';
import Select from '../../src/renderer/src/components/ui/controls/Select.svelte';
import { cleanup, installPopoverStub, keyboard, render } from './helpers';
let restore: () => void;
beforeEach(() => {
  restore = installPopoverStub();
});
afterEach(async () => {
  await cleanup();
  restore();
});
const options = [
  { value: 'a', label: 'Alpha' },
  { value: 'b', label: 'Blocked', disabled: true },
  { value: 'g', label: 'Gamma' }
];
it('opens a custom listbox, skips disabled options, and commits through the native change event', () => {
  const change = vi.fn();
  const valueChange = vi.fn();
  const root = render(Select, {
    value: 'a',
    options,
    onchange: change,
    onvaluechange: valueChange,
    'aria-label': 'Preset',
    id: 'preset',
    name: 'preset'
  });
  const trigger = root.querySelector<HTMLButtonElement>('[role="combobox"]')!;
  trigger.focus();
  keyboard(trigger, 'ArrowDown');
  expect(trigger.getAttribute('aria-expanded')).toBe('true');
  expect(root.querySelector('[role="option"][aria-selected="true"]')?.textContent).toContain(
    'Alpha'
  );
  keyboard(trigger, 'ArrowDown');
  expect(
    document.getElementById(trigger.getAttribute('aria-activedescendant')!)?.textContent
  ).toContain('Gamma');
  keyboard(trigger, 'Enter');
  expect(valueChange).toHaveBeenCalledExactlyOnceWith('g');
  expect(change).toHaveBeenCalledOnce();
  expect(root.querySelector('select')!.value).toBe('g');
  expect(trigger.textContent).toContain('Gamma');
  expect(trigger.getAttribute('aria-expanded')).toBe('false');
  expect(document.activeElement).toBe(trigger);
});
it('supports typeahead, Home/End, Escape cancellation and normal Tab navigation', () => {
  const changed = vi.fn();
  const root = render(Select, { value: 'a', options, onvaluechange: changed });
  const trigger = root.querySelector<HTMLButtonElement>('[role="combobox"]')!;
  keyboard(trigger, 'g');
  expect(
    document.getElementById(trigger.getAttribute('aria-activedescendant')!)?.textContent
  ).toContain('Gamma');
  keyboard(trigger, 'Escape');
  expect(changed).not.toHaveBeenCalled();
  keyboard(trigger, 'End');
  keyboard(trigger, 'Home');
  expect(
    document.getElementById(trigger.getAttribute('aria-activedescendant')!)?.textContent
  ).toContain('Alpha');
  keyboard(trigger, 'Tab');
  expect(trigger.getAttribute('aria-expanded')).toBe('false');
});
it('dismisses on outside click and retains option groups, option mutations and inherited disabling', async () => {
  const root = render(Select, {
    value: 'x',
    children: createRawSnippet(() => ({
      render: () =>
        '<optgroup label="Group"><option value="x">Example</option><option value="y" disabled>Unavailable</option></optgroup>'
    }))
  });
  const trigger = root.querySelector<HTMLButtonElement>('[role="combobox"]')!;
  flushSync(() => trigger.click());
  expect(root.textContent).toContain('Group');
  expect(root.querySelectorAll('[role="option"]')[1].getAttribute('disabled')).not.toBeNull();
  flushSync(() => document.body.dispatchEvent(new PointerEvent('pointerdown', { bubbles: true })));
  expect(trigger.getAttribute('aria-expanded')).toBe('false');
  root.querySelector('option')!.textContent = 'Renamed';
  await vi.waitFor(() => {
    flushSync();
    expect(trigger.textContent).toContain('Renamed');
  });
});
it('keeps labels, required validation and form data on the appropriate controls', () => {
  const root = render(Select, {
    id: 'format',
    value: '',
    name: 'format',
    required: true,
    options: [
      { value: '', label: 'Choose' },
      { value: 'jxl', label: 'JPEG XL' }
    ]
  });
  const form = document.createElement('form');
  document.body.append(form);
  form.append(root);
  const label = document.createElement('label');
  label.htmlFor = 'format';
  label.textContent = 'Format';
  form.prepend(label);
  const trigger = root.querySelector<HTMLButtonElement>('[role="combobox"]')!;
  expect(label.control).toBe(trigger);
  expect(form.checkValidity()).toBe(false);
  expect(document.activeElement).toBe(trigger);
  keyboard(trigger, 'End');
  keyboard(trigger, 'Enter');
  expect(form.checkValidity()).toBe(true);
  expect(new FormData(form).get('format')).toBe('jxl');
});
it('synchronizes a native form reset without reporting it as a user selection', async () => {
  const change = vi.fn();
  const root = render(Select, { value: 'a', options, onvaluechange: change });
  const form = document.createElement('form');
  document.body.append(form);
  form.append(root);
  const native = root.querySelector('select')!;
  flushSync(() => {
    native.value = 'g';
    native.dispatchEvent(new Event('change', { bubbles: true }));
  });
  change.mockClear();
  form.reset();
  await tick();
  flushSync();
  expect(root.querySelector('[role="combobox"]')!.textContent).toContain('Alpha');
  expect(change).not.toHaveBeenCalled();
});
it('does not open inside a disabled fieldset, including when it is disabled while open', async () => {
  const root = render(Select, { value: 'a', options });
  const fieldset = document.createElement('fieldset');
  document.body.append(fieldset);
  fieldset.append(root);
  const trigger = root.querySelector<HTMLButtonElement>('[role="combobox"]')!;
  flushSync(() => trigger.click());
  fieldset.disabled = true;
  await vi.waitFor(() => {
    flushSync();
    expect(trigger.getAttribute('aria-expanded')).toBe('false');
  });
  flushSync(() => trigger.click());
  expect(trigger.getAttribute('aria-expanded')).toBe('false');
});
