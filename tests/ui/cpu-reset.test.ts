import { afterEach, expect, it, vi } from 'vitest';
import { flushSync } from 'svelte';
import CpuSettings from '../../src/renderer/src/components/encoding/CpuSettings.svelte';
import { defaultSettings } from '../../src/shared/settings';
import { cleanup, render } from './helpers';

afterEach(cleanup);

it('resets CPU settings individually to their defaults', () => {
  const update = vi.fn();
  const root = render(CpuSettings, {
    settings: { ...defaultSettings(), encoderThreads: 8, manualEncoderThreads: 8, maxJobs: 21 },
    cpu: { model: 'CPU', logicalThreads: 16, recommendedJobs: 6 },
    update,
    open: true
  });
  const reset = (label: string) => {
    const button = root.querySelector<HTMLButtonElement>(
      `[aria-label="Reset ${label} to default"]`
    )!;
    expect(button).not.toBeNull();
    flushSync(() => button.click());
  };
  reset('Jobs at once');
  expect(update).toHaveBeenLastCalledWith({ maxJobs: 6 });
  reset('Encoder threads per job');
  expect(update).toHaveBeenLastCalledWith({ encoderThreads: 2, manualEncoderThreads: 2 });
  reset('Automatic CPU balancing');
  expect(update).toHaveBeenLastCalledWith({ encoderThreads: 'auto', manualEncoderThreads: 8 });
});

it('omits reset buttons when the displayed values are already at their defaults', () => {
  const root = render(CpuSettings, {
    settings: { ...defaultSettings(), encoderThreads: 2, manualEncoderThreads: 2, maxJobs: 2 },
    update: vi.fn(),
    open: true
  });
  expect(root.querySelector('[aria-label="Reset Jobs at once to default"]')?.getAttribute('aria-hidden')).toBe('true');
  expect(root.querySelector('[aria-label="Reset Encoder threads per job to default"]')?.getAttribute('aria-hidden')).toBe('true');
});

it('omits the automatic reset and disables manual resets during automatic balancing', () => {
  const root = render(CpuSettings, {
    settings: defaultSettings(),
    cpu: { model: 'CPU', logicalThreads: 64, recommendedJobs: 6 },
    update: vi.fn(),
    open: true
  });
  expect(root.querySelector('[aria-label="Reset Automatic CPU balancing to default"]')?.getAttribute('aria-hidden')).toBe('true');
  const manual = root.querySelector<HTMLButtonElement>(
    '[aria-label="Reset Encoder threads per job to default"]'
  );
  expect(manual?.disabled).toBe(true);
});

it('shows the switch state to the left of the CPU control', () => {
  for (const [threads, text] of [
    ['auto', 'On'],
    [2, 'Off']
  ] as const) {
    const root = render(CpuSettings, {
      settings: { ...defaultSettings(), encoderThreads: threads },
      update: vi.fn(),
      open: true
    });
    const control = root.querySelector<HTMLElement>('[role="switch"]')!;
    const label = control.closest('.switch')!;
    expect(label.querySelector('.state-text')?.textContent).toBe(text);
    expect(control.previousElementSibling?.textContent).toBe(text);
  }
});

it('toggles automatic balancing when its visible label is clicked', () => {
  const update = vi.fn();
  const root = render(CpuSettings, { settings: defaultSettings(), update, open: true });
  const control = root.querySelector<HTMLElement>('[role="switch"]')!;
  const label = control.closest('label')!;
  expect(control.getAttribute('aria-label')).toBe('Automatic CPU balancing');
  flushSync(() => label.click());
  expect(update).toHaveBeenCalledWith(expect.objectContaining({ encoderThreads: expect.any(Number) }));
});
