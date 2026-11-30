import { afterEach, expect, it, vi } from 'vitest';
import { flushSync } from 'svelte';
import {
  Button,
  IconButton,
  TextInput,
  NumberInput,
  Checkbox,
  Select
} from '../../src/renderer/src/components/ui/controls';
import { cleanup, render, text } from './helpers';
afterEach(cleanup);
it('defaults buttons to type button, forwards clicks, and prevents busy/disabled activation', () => {
  const click = vi.fn();
  const root = render(Button, { children: text('Convert'), onclick: click });
  const button = root.querySelector('button')!;
  expect(button.type).toBe('button');
  button.click();
  expect(click).toHaveBeenCalledOnce();
  const busy = render(Button, {
    children: text('Working'),
    busy: true,
    onclick: click
  }).querySelector('button')!;
  expect(busy.disabled).toBe(true);
  expect(busy.getAttribute('aria-busy')).toBe('true');
  busy.click();
  expect(click).toHaveBeenCalledOnce();
});
it('requires an accessible label for icon-only actions', () => {
  const button = render(IconButton, {
    label: 'Remove queued image',
    children: text('×')
  }).querySelector('button')!;
  expect(button.getAttribute('aria-label')).toBe('Remove queued image');
});
it('reports text input and preserves native field attributes', () => {
  const change = vi.fn();
  const input = render(TextInput, {
    value: 'old',
    onvaluechange: change,
    maxlength: 30,
    'aria-label': 'Subfolder'
  }).querySelector('input')!;
  flushSync(() => {
    input.value = 'new';
    input.dispatchEvent(new Event('input', { bubbles: true }));
  });
  expect(change).toHaveBeenCalledWith('new');
  expect(input.maxLength).toBe(30);
});
it('reports empty numeric values as undefined while retaining native min/max/step', () => {
  const change = vi.fn();
  const input = render(NumberInput, {
    value: 5,
    min: 1,
    max: 10,
    step: 1,
    onvaluechange: change,
    'aria-label': 'Effort'
  }).querySelector('input')!;
  flushSync(() => {
    input.value = '';
    input.dispatchEvent(new Event('input', { bubbles: true }));
  });
  expect(change).toHaveBeenCalledWith(undefined);
  expect(input.min).toBe('1');
  expect(input.max).toBe('10');
});
it('handles an indeterminate checkbox and clears mixed state on user selection', () => {
  const change = vi.fn();
  const root = render(Checkbox, {
    label: 'Select all',
    indeterminate: true,
    oncheckedchange: change
  });
  const input = root.querySelector('input')!;
  expect(input.indeterminate).toBe(true);
  flushSync(() => input.click());
  expect(input.indeterminate).toBe(false);
  expect(change).toHaveBeenCalledWith(true);
  expect(root.textContent).toContain('Select all');
});
it('renders select options including disabled choices and reports selection changes', () => {
  const change = vi.fn();
  const select = render(Select, {
    value: 'a',
    options: [
      { value: 'a', label: 'A' },
      { value: 'b', label: 'B' },
      { value: 'c', label: 'C', disabled: true }
    ],
    onvaluechange: change,
    'aria-label': 'Preset'
  }).querySelector('select')!;
  expect(select.options[2].disabled).toBe(true);
  flushSync(() => {
    select.value = 'b';
    select.dispatchEvent(new Event('change', { bubbles: true }));
  });
  expect(change).toHaveBeenCalledWith('b');
});
