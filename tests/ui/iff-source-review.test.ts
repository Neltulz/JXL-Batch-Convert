import { afterEach, expect, it, vi } from 'vitest';
import { flushSync } from 'svelte';
import SourceReviewDialog from '../../src/renderer/src/components/files/SourceReviewDialog.svelte';
import type { ColorChoicePreview } from '../../src/shared/types';
import { defaultSettings } from '../../src/shared/settings';
import { cleanup, keyboard, render } from './helpers';

afterEach(cleanup);

const file = {
  id: 'iff',
  name: 'render.iff',
  path: 'E:\\images\\render.iff',
  directory: 'E:\\images',
  extension: '.iff',
  size: 1024
};
const previews: ColorChoicePreview[] = ['srgb', 'linear-srgb', 'acescg'].map((interpretation) => ({
  interpretation: interpretation as ColorChoicePreview['interpretation'],
  preview: { dataUrl: `data:image/png;base64,${interpretation}`, width: 1024, height: 512 }
}));
const ready = { status: 'ready' as const, summary: 'Preview ready.' };
function button(root: HTMLElement, text: string): HTMLButtonElement {
  return [...root.querySelectorAll('button')].find((item) => item.textContent?.trim() === text)!;
}
function radio(root: HTMLElement, choice: string): HTMLInputElement {
  return root.querySelector<HTMLInputElement>(`input[type="radio"][value="${choice}"]`)!;
}

it('puts the large comparison and three radio image tiles first, with compression collapsed', () => {
  const root = render(SourceReviewDialog, {
    open: true,
    file,
    choice: 'srgb',
    inspection: ready,
    previews,
    onapply: vi.fn(),
    onpreview: vi.fn()
  });
  expect(root.querySelector('.body')!.firstElementChild?.getAttribute('aria-label')).toBe(
    'IFF color previews'
  );
  expect(root.querySelectorAll('.tile img')).toHaveLength(3);
  expect(root.querySelectorAll('input[type="radio"]')).toHaveLength(3);
  expect(root.querySelector('.comparison img[alt="render.iff: sRGB"]')?.getAttribute('src')).toBe(
    previews[0].preview!.dataUrl
  );
  expect(root.querySelector('[aria-expanded="false"]')?.textContent).toContain(
    'Compression settings'
  );
  expect(root.querySelector('.disclosure .body[aria-hidden="true"]')?.hasAttribute('inert')).toBe(
    true
  );
  expect(root.querySelector('.explanation, .facts, .source-path, .hint')).toBeNull();
  expect(root.querySelector('[aria-label="About IFF color previews"]')).not.toBeNull();
  expect(root.querySelector('[title]')).toBeNull();
  expect(button(root, 'Inspect and preview')).toBeUndefined();
  expect(button(root, 'Retry previews')).toBeUndefined();
});

it('selects by clicking a thumbnail, updates the large image and compares the previous choice', () => {
  const changed = vi.fn();
  const apply = vi.fn();
  const root = render(SourceReviewDialog, {
    open: true,
    file,
    choice: 'srgb',
    inspection: ready,
    previews,
    onchoicechange: changed,
    onapply: apply
  });
  flushSync(() => radio(root, 'acescg').closest('label')!.click());
  expect(changed).toHaveBeenLastCalledWith('acescg');
  expect(radio(root, 'acescg').checked).toBe(true);
  expect(root.querySelector('.comparison img[alt="render.iff: ACEScg"]')?.getAttribute('src')).toBe(
    previews[2].preview!.dataUrl
  );
  expect(root.querySelector('.comparison img[alt="render.iff: sRGB comparison"]')).not.toBeNull();
  flushSync(() => button(root, 'Use for this file').click());
  expect(apply).toHaveBeenCalledWith('acescg');
});

it('supports arrow, Home and End keys on the image radio group and retains focus', () => {
  const changed = vi.fn();
  const root = render(SourceReviewDialog, {
    open: true,
    file,
    choice: 'srgb',
    previews,
    onchoicechange: changed,
    onapply: vi.fn()
  });
  keyboard(radio(root, 'srgb'), 'ArrowRight');
  expect(changed).toHaveBeenLastCalledWith('linear-srgb');
  expect(document.activeElement).toBe(radio(root, 'linear-srgb'));
  keyboard(radio(root, 'linear-srgb'), 'End');
  expect(radio(root, 'acescg').checked).toBe(true);
  keyboard(radio(root, 'acescg'), 'ArrowRight');
  expect(radio(root, 'srgb').checked).toBe(true);
  keyboard(radio(root, 'srgb'), 'ArrowLeft');
  expect(radio(root, 'acescg').checked).toBe(true);
  keyboard(radio(root, 'acescg'), 'Home');
  expect(radio(root, 'srgb').checked).toBe(true);
});

it('uses a native keyboard accessible range input to reveal either interpretation', () => {
  const root = render(SourceReviewDialog, {
    open: true,
    file,
    choice: 'srgb',
    previews,
    onapply: vi.fn()
  });
  const divider = root.querySelector<HTMLInputElement>('input[type="range"]')!;
  expect(divider.min).toBe('0');
  expect(divider.max).toBe('100');
  expect(divider.step).toBe('1');
  expect(divider.getAttribute('aria-label')).toBe('Compare Linear sRGB with sRGB');
  for (const position of ['0', '35', '100']) {
    flushSync(() => {
      divider.value = position;
      divider.dispatchEvent(new Event('input', { bubbles: true }));
    });
    expect(divider.getAttribute('aria-valuetext')).toBe(
      `${position}% Linear sRGB, ${100 - Number(position)}% sRGB`
    );
    expect(root.querySelector('.comparison')?.getAttribute('style')).toContain(
      `--split: ${position}%`
    );
  }
});

it('never compares against a guessed source or failed interpretation', () => {
  const root = render(SourceReviewDialog, {
    open: true,
    file,
    choice: 'srgb',
    previews: [previews[0], { ...previews[1], previewError: 'Conversion failed.' }],
    sourcePreview: { dataUrl: 'data:image/png;base64,guessed', width: 192, height: 96 },
    onapply: vi.fn()
  });
  expect(root.querySelector('input[type="range"]')).toBeNull();
  expect(root.querySelectorAll('.comparison img')).toHaveLength(1);
  expect(root.querySelector('img[src="data:image/png;base64,guessed"]')).toBeNull();
});

it('shows compact loading feedback and prevents selecting or applying while previews render', () => {
  const root = render(SourceReviewDialog, {
    open: true,
    file,
    choice: 'srgb',
    busy: true,
    onapply: vi.fn(),
    onpreview: vi.fn()
  });
  expect(root.querySelector('[aria-busy="true"]')).not.toBeNull();
  expect(root.querySelector('[role="status"]')?.textContent).toContain('Rendering previews');
  expect(radio(root, 'srgb').closest('fieldset')!.disabled).toBe(true);
  expect(button(root, 'Use for this file').disabled).toBe(true);
  expect(button(root, 'Retry previews')).toBeUndefined();
});

it('shows errors, rejects unsafe image URLs and allows retry without applying an unverified choice', () => {
  const retry = vi.fn();
  const root = render(SourceReviewDialog, {
    open: true,
    file,
    choice: 'srgb',
    inspection: { status: 'blocked', summary: 'No verified preview is available.' },
    error: 'Renderer timed out.',
    previews: [
      { ...previews[0], preview: { dataUrl: 'file:///private.png', width: 64, height: 64 } }
    ],
    onapply: vi.fn(),
    onpreview: retry
  });
  expect(root.textContent).toContain('Renderer timed out.');
  expect(root.querySelector('img')).toBeNull();
  expect(button(root, 'Use for this file').disabled).toBe(true);
  flushSync(() => button(root, 'Retry previews').click());
  expect(retry).toHaveBeenCalledWith('srgb');
});

it('retains compression overrides below the previews with tooltip help and validation', () => {
  const changed = vi.fn();
  const clear = vi.fn();
  const root = render(SourceReviewDialog, {
    open: true,
    file,
    choice: 'srgb',
    previews,
    inspection: ready,
    settings: { ...defaultSettings(), effort: 7 },
    onoverrideschange: changed,
    onclear: clear,
    onapply: vi.fn()
  });
  const heading = root.querySelector<HTMLElement>('[aria-expanded="false"]')!;
  keyboard(heading, 'Enter');
  expect(heading.getAttribute('aria-expanded')).toBe('true');
  expect(root.querySelector('.disclosure .body[aria-hidden="false"]')?.hasAttribute('inert')).toBe(
    false
  );
  expect(root.querySelectorAll('.settings-group')).toHaveLength(1);
  expect(root.querySelector('[aria-label="About Encoder effort"]')).not.toBeNull();
  const globalEffort = [...root.querySelectorAll('label')]
    .find((label) => label.textContent?.trim() === 'Use global effort')!
    .querySelector('input')!;
  flushSync(() => globalEffort.click());
  expect(changed).toHaveBeenLastCalledWith({ effort: 7 }, true);
  const effort = root.querySelector<HTMLInputElement>('input[type="number"][max="11"]')!;
  flushSync(() => {
    effort.value = '12';
    effort.dispatchEvent(new Event('input', { bubbles: true }));
  });
  expect(changed).toHaveBeenLastCalledWith({ effort: 7 }, false);
  expect(button(root, 'Use for this file').disabled).toBe(true);
  expect(root.textContent).toContain('Enter a whole-number effort from 1 to 11.');
  flushSync(() => button(root, 'Use global settings').click());
  expect(clear).not.toHaveBeenCalled();
  flushSync(() => button(root, 'Clear file settings').click());
  expect(clear).toHaveBeenCalledOnce();
});
