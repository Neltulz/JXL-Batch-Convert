interface ContextOptions {
  onopen: (x: number, y: number, opener: HTMLElement | null) => void;
  disabled?: boolean;
}
export function contextTrigger(
  node: HTMLElement,
  initial: ContextOptions
): { update(options: ContextOptions): void; destroy(): void } {
  let options = initial;
  const open = (x: number, y: number): void =>
    options.onopen(x, y, document.activeElement as HTMLElement | null);
  function pointer(event: MouseEvent): void {
    if (!options.disabled) {
      event.preventDefault();
      open(event.clientX, event.clientY);
    }
  }
  function keydown(event: KeyboardEvent): void {
    if (
      !options.disabled &&
      (event.key === 'ContextMenu' || (event.shiftKey && event.key === 'F10'))
    ) {
      event.preventDefault();
      const rect = (event.target as HTMLElement).getBoundingClientRect();
      open(rect.left, rect.bottom);
    }
  }
  node.addEventListener('contextmenu', pointer);
  node.addEventListener('keydown', keydown);
  return {
    update(next) {
      options = next;
    },
    destroy() {
      node.removeEventListener('contextmenu', pointer);
      node.removeEventListener('keydown', keydown);
    }
  };
}
