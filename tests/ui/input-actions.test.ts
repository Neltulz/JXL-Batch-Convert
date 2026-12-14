import { afterEach, expect, it, vi } from 'vitest';
import { flushSync } from 'svelte';
import { NumberInput, TextInput } from '../../src/renderer/src/components/ui/controls';
import EncodingSettings from '../../src/renderer/src/components/EncodingSettings.svelte';
import { defaultSettings } from '../../src/shared/settings';
import { cleanup, render } from './helpers';
afterEach(cleanup);
function click(root: HTMLElement, label: string): void {
  flushSync(() => root.querySelector<HTMLButtonElement>(`[aria-label="${label}"]`)!.click());
}
it('clears numeric values and resets to the supplied default through both event callbacks', () => {
  const inputChange = vi.fn();
  const change = vi.fn();
  const root = render(NumberInput, {
    value: 10,
    resetValue: 7,
    onvaluechange: inputChange,
    onchange: change,
    min: 1,
    max: 10
  });
  click(root, 'Clear value');
  expect(root.querySelector('input')!.value).toBe('');
  expect(inputChange).toHaveBeenLastCalledWith(undefined);
  click(root, 'Reset to default');
  expect(root.querySelector('input')!.value).toBe('7');
  expect(inputChange).toHaveBeenLastCalledWith(7);
  expect(change).toHaveBeenCalledTimes(2);
});
it('uses native fractional stepping and stops at the numeric bounds', () => {
  const root = render(NumberInput, { value: 0.5, min: 0, max: 0.75, step: 0.25 });
  click(root, 'Increase value');
  expect(root.querySelector('input')!.valueAsNumber).toBeCloseTo(0.75);
  expect(root.querySelector<HTMLButtonElement>('[aria-label="Increase value"]')!.disabled).toBe(
    true
  );
  click(root, 'Decrease value');
  expect(root.querySelector('input')!.valueAsNumber).toBeCloseTo(0.5);
});
it('preserves the original fallback default after editing and offers no mutating actions for readonly inputs', () => {
  const root = render(TextInput, { value: 'initial' });
  const input = root.querySelector('input')!;
  flushSync(() => {
    input.value = 'changed';
    input.dispatchEvent(new Event('input', { bubbles: true }));
  });
  click(root, 'Reset to default');
  expect(input.value).toBe('initial');
  click(root, 'Clear value');
  expect(input.value).toBe('');
  expect(
    render(TextInput, { value: 'directory', readonly: true }).querySelector('button')
  ).toBeNull();
});
it('keeps valid settings intact when a slider value is empty or invalid', () => {
  const change = vi.fn();
  const root = render(EncodingSettings, {
    settings: { ...defaultSettings(), effort: 10 },
    disabled: false,
    onchange: change
  });
  const effortId = [...root.querySelectorAll('label')].find(
    (label) => label.textContent === 'Effort'
  )!.htmlFor;
  const input = root.querySelector<HTMLInputElement>(`[id="${effortId}"]`)!;
  flushSync(() => {
    input.value = '';
    input.dispatchEvent(new Event('change', { bubbles: true }));
  });
  expect(change).not.toHaveBeenCalled();
  flushSync(() => {
    input.value = '7';
    input.dispatchEvent(new Event('change', { bubbles: true }));
  });
  expect(change).toHaveBeenLastCalledWith(expect.objectContaining({ effort: 7 }));
});
