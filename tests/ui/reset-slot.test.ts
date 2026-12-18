import { afterEach, expect, it, vi } from 'vitest';
import ResetIcon from '../../src/renderer/src/components/ui/controls/ResetIcon.svelte';
import { cleanup, render } from './helpers';

afterEach(cleanup);

it('reserves the same space with and without an available reset', () => {
  const reset = vi.fn();
  const hidden = render(ResetIcon, { label: 'Example', visible: false, onreset: reset });
  const shown = render(ResetIcon, { label: 'Example', visible: true, onreset: reset });
  const emptySlot = hidden.querySelector<HTMLElement>('.reset-slot')!;
  const filledSlot = shown.querySelector<HTMLElement>('.reset-slot')!;

  expect(hidden.querySelector('button')?.getAttribute('aria-hidden')).toBe('true');
  expect(hidden.querySelector('button')?.disabled).toBe(true);
  expect(hidden.querySelector('button')?.tabIndex).toBe(-1);
  expect(shown.querySelector('button')?.getAttribute('aria-hidden')).toBe('false');
  expect(emptySlot.tagName).toBe(filledSlot.tagName);
  expect(emptySlot.className).toBe(filledSlot.className);
  shown.querySelector<HTMLButtonElement>('button')!.click();
  expect(reset).toHaveBeenCalledOnce();
});
