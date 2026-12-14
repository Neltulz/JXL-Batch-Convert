import { expect, it, vi } from 'vitest';
import { dismissLayer } from '../../src/renderer/src/components/ui/behaviors/dismiss';
import { restoreFocus } from '../../src/renderer/src/components/ui/behaviors/focus';

it('dismisses only the top active layer and releases listeners on destruction', () => {
  const parent = document.createElement('div');
  const child = document.createElement('div');
  parent.append(child);
  document.body.append(parent);
  const first = vi.fn();
  const second = vi.fn();
  const a = dismissLayer(parent, { enabled: true, ondismiss: first });
  const b = dismissLayer(child, { enabled: true, ondismiss: second });
  try {
    document.body.dispatchEvent(new PointerEvent('pointerdown', { bubbles: true }));
    expect(second).toHaveBeenCalledOnce();
    expect(first).not.toHaveBeenCalled();
    b.update({ enabled: false, ondismiss: second });
    document.body.dispatchEvent(new PointerEvent('pointerdown', { bubbles: true }));
    expect(first).toHaveBeenCalledOnce();
  } finally {
    a.destroy();
    b.destroy();
    parent.remove();
  }
  document.body.dispatchEvent(new PointerEvent('pointerdown', { bubbles: true }));
  expect(first).toHaveBeenCalledOnce();
  expect(second).toHaveBeenCalledOnce();
});
it('does not let background overlays consume a native modal dialog Escape', () => {
  const background = document.createElement('div');
  document.body.append(background);
  const dismissed = vi.fn();
  const action = dismissLayer(background, { enabled: true, ondismiss: dismissed });
  const dialog = document.createElement('dialog');
  document.body.append(dialog);
  dialog.showModal();
  try {
    const event = new KeyboardEvent('keydown', { key: 'Escape', bubbles: true, cancelable: true });
    dialog.dispatchEvent(event);
    expect(event.defaultPrevented).toBe(false);
    expect(dismissed).not.toHaveBeenCalled();
  } finally {
    action.destroy();
    dialog.close();
    dialog.remove();
    background.remove();
  }
});
it('restores connected enabled openers without targeting detached or disabled controls', () => {
  const button = document.createElement('button');
  document.body.append(button);
  restoreFocus(button);
  expect(document.activeElement).toBe(button);
  button.remove();
  restoreFocus(button);
  expect(document.activeElement).not.toBe(button);
});
