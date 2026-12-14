export type DismissReason = 'outside' | 'escape';
interface DismissOptions {
  enabled: boolean;
  ondismiss: (reason: DismissReason) => void;
}
const layers: HTMLElement[] = [];
export function dismissLayer(
  node: HTMLElement,
  initial: DismissOptions
): { update(options: DismissOptions): void; destroy(): void } {
  let options = initial;
  function topmost(): boolean {
    // A native modal owns dismissal while it is open. Background layers must
    // not consume its Escape key; layers inside the modal still work normally.
    const modal = [...document.querySelectorAll<HTMLDialogElement>('dialog[open]')].at(-1);
    return options.enabled && layers.at(-1) === node && (!modal || modal.contains(node));
  }
  function unregister(): void {
    const index = layers.indexOf(node);
    if (index >= 0) layers.splice(index, 1);
  }
  function sync(): void {
    unregister();
    if (options.enabled) layers.push(node);
  }
  function outside(event: PointerEvent): void {
    if (topmost() && !event.composedPath().includes(node)) options.ondismiss('outside');
  }
  function keydown(event: KeyboardEvent): void {
    if (topmost() && event.key === 'Escape' && !event.defaultPrevented) {
      event.preventDefault();
      options.ondismiss('escape');
    }
  }
  sync();
  document.addEventListener('pointerdown', outside, true);
  document.addEventListener('keydown', keydown);
  return {
    update(next) {
      const changed = next.enabled !== options.enabled;
      options = next;
      if (changed) sync();
    },
    destroy() {
      unregister();
      document.removeEventListener('pointerdown', outside, true);
      document.removeEventListener('keydown', keydown);
    }
  };
}
