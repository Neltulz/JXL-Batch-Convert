import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { flushSync } from 'svelte';
import EncodingSettings from '../../src/renderer/src/components/EncodingSettings.svelte';
import { defaultSettings } from '../../src/shared/settings';
import { cleanup, installPopoverStub, render } from './helpers';

let restorePopover: () => void;
beforeEach(() => {
  restorePopover = installPopoverStub();
});
afterEach(async () => {
  await cleanup();
  restorePopover();
});

it('switches between the four encoding tabs and displays the selected settings', () => {
  const root = render(EncodingSettings, {
    settings: defaultSettings(),
    disabled: false,
    onchange: vi.fn()
  });
  const tabs = [...root.querySelectorAll<HTMLElement>('[role="tab"]')];
  expect(tabs.map((tab) => tab.textContent?.trim())).toEqual([
    'Quality',
    'CPU & Jobs',
    'Advanced Encoding',
    'Resource Limits'
  ]);
  expect(root.querySelector('[aria-label="Distance"]')).not.toBeNull();
  const reset = [...root.querySelectorAll('button')].find((button) => button.textContent?.includes("Reset this page's settings"))!;
  expect(reset.closest('.settings-page-scroll')).toBeNull();
  expect(root.querySelector('[aria-label="Distance"]')?.closest('.settings-page-scroll')).not.toBeNull();
  for (const [index, control] of [
    [1, '[aria-label="About automatic CPU balancing"]'],
    [2, '[aria-label="About encoding mode"]'],
    [3, 'section.settings-group']
  ] as const) {
    flushSync(() => tabs[index].click());
    expect(tabs[index].getAttribute('aria-selected')).toBe('true');
    expect(root.querySelector(control)).not.toBeNull();
    expect(root.querySelector('[aria-label="Distance"]')).toBeNull();
  }
  flushSync(() => tabs[0].click());
  expect(root.querySelector('[aria-label="Distance"]')).not.toBeNull();
});

it('changes a slider through the existing settings callback and formats distance without altering it', () => {
  const change = vi.fn();
  const distance = 1.1080000000000003;
  const root = render(EncodingSettings, {
    settings: { ...defaultSettings(), distance, encoderThreads: 2 },
    disabled: false,
    onchange: change
  });
  expect(root.querySelector<HTMLInputElement>('input[aria-label="Distance"]')?.value).toBe('1.11');
  expect(change).not.toHaveBeenCalled();
  const heading = [...root.querySelectorAll<HTMLElement>('[role="tab"]')].find((node) =>
    node.textContent?.includes('CPU & Jobs')
  )!;
  flushSync(() => heading.click());
  const slider = root.querySelector<HTMLInputElement>('[aria-label="Jobs at once slider"]')!;
  flushSync(() => {
    slider.value = '4';
    slider.dispatchEvent(new Event('input', { bubbles: true }));
  });
  expect(change).not.toHaveBeenCalled();
  flushSync(() => slider.dispatchEvent(new Event('change', { bubbles: true })));
  expect(change).toHaveBeenLastCalledWith(expect.objectContaining({ maxJobs: 4, distance }));
});

it('uses custom step buttons for slider values while retaining fractional distance precision', () => {
  const change = vi.fn();
  const root = render(EncodingSettings, {
    settings: { ...defaultSettings(), distance: 0.01 },
    disabled: false,
    onchange: change
  });
  const input = root.querySelector<HTMLInputElement>('input[aria-label="Distance"]')!;
  const frame = input.parentElement!;
  const increase = frame.querySelector<HTMLButtonElement>('[aria-label="Increase value"]')!;
  expect(increase).not.toBeNull();
  flushSync(() => increase.click());
  expect(change).toHaveBeenLastCalledWith(expect.objectContaining({ distance: 0.11 }));
});

it('shows each effort name and tradeoff color while dragging', () => {
  const change = vi.fn();
  const root = render(EncodingSettings, {
    settings: defaultSettings(),
    disabled: false,
    onchange: change
  });
  const slider = root.querySelector<HTMLInputElement>('[aria-label="Effort slider"]')!;
  expect(slider.getAttribute('aria-valuetext')).toBe('7 · Squirrel · Recommended');
  expect(slider.style.getPropertyValue('--quality-color')).toBe('hsl(120 75% 48%)');
  for (const [value, name, color] of [
    [1, 'Lightning', 'hsl(0 75% 48%)'],
    [4, 'Cheetah', 'hsl(60 75% 48%)'],
    [9, 'Tortoise', 'hsl(40 75% 48%)'],
    [10, 'Glacier', 'hsl(0 75% 48%)'],
    [11, 'Tectonic Plate', 'hsl(0 75% 48%)']
  ] as const) {
    flushSync(() => {
      slider.value = String(value);
      slider.dispatchEvent(new Event('input', { bubbles: true }));
    });
    expect(slider.getAttribute('aria-valuetext')).toBe(`${value} · ${name}`);
    expect(slider.style.getPropertyValue('--quality-color')).toBe(color);
  }
  expect(change).not.toHaveBeenCalled();
  flushSync(() => slider.dispatchEvent(new Event('change', { bubbles: true })));
  expect(change).toHaveBeenLastCalledWith(expect.objectContaining({ effort: 11 }));
});
