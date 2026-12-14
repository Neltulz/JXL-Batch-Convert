import { afterEach, expect, it } from 'vitest';
import { flushSync } from 'svelte';
import Disclosure from '../../src/renderer/src/components/ui/layout/Disclosure.svelte';
import { cleanup, keyboard, render, text } from './helpers';

afterEach(cleanup);

it('opens with mouse and keyboard, and keeps closed content inaccessible', () => {
  const root = render(Disclosure, { label: 'Advanced', children: text('Contents') });
  const heading = root.querySelector<HTMLElement>('[role="button"]')!;
  const body = root.querySelector<HTMLElement>(`[id="${heading.getAttribute('aria-controls')}"]`)!;
  expect(heading.getAttribute('aria-expanded')).toBe('false');
  expect(body.hasAttribute('inert')).toBe(true);
  expect(body.getAttribute('aria-hidden')).toBe('true');
  flushSync(() => heading.click());
  expect(heading.getAttribute('aria-expanded')).toBe('true');
  expect(root.querySelector('.disclosure')?.classList.contains('expanded')).toBe(true);
  expect(root.querySelector('.disclosure')?.getAttribute('style')).toContain(
    '--disclosure-expanded'
  );
  expect(body.hasAttribute('inert')).toBe(false);
  keyboard(heading, ' ');
  expect(heading.getAttribute('aria-expanded')).toBe('false');
  expect(root.querySelector('.disclosure')?.classList.contains('expanded')).toBe(false);
  expect(root.querySelector('.disclosure')?.getAttribute('style') ?? '').not.toContain(
    '--disclosure-expanded'
  );
  keyboard(heading, 'Enter');
  expect(heading.getAttribute('aria-expanded')).toBe('true');
  const doubleClick = new MouseEvent('dblclick', { bubbles: true, cancelable: true });
  heading.dispatchEvent(doubleClick);
  expect(doubleClick.defaultPrevented).toBe(true);
});
