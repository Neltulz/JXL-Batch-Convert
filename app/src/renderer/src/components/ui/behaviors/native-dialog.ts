import { restoreFocus } from './focus';
interface DialogOptions {
  open: boolean;
  onclose: (value: string) => void;
  oncancel?: (event: Event) => void;
}
export function nativeDialog(
  node: HTMLDialogElement,
  initial: DialogOptions
): { update(options: DialogOptions): void; destroy(): void } {
  let options = initial;
  let opener: HTMLElement | null = null;
  function sync(): void {
    if (options.open && !node.open) {
      opener = document.activeElement as HTMLElement | null;
      node.returnValue = '';
      node.showModal();
    } else if (!options.open && node.open) node.close();
  }
  const closed = (): void => {
    restoreFocus(opener);
    options.onclose(node.returnValue);
  };
  const cancelled = (event: Event): void => options.oncancel?.(event);
  node.addEventListener('close', closed);
  node.addEventListener('cancel', cancelled);
  sync();
  return {
    update(next) {
      options = next;
      sync();
    },
    destroy() {
      node.removeEventListener('close', closed);
      node.removeEventListener('cancel', cancelled);
      if (node.open) {
        node.close();
        restoreFocus(opener);
      }
    }
  };
}
