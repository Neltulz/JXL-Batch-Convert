import { placeMenu } from '../../menu/placement';
export interface PopoverOptions {
  open: boolean;
  anchor: HTMLElement;
  onchange: (open: boolean) => void;
  matchWidth?: boolean;
  flip?: boolean;
}
export function nativePopover(
  node: HTMLElement,
  initial: PopoverOptions
): { update(options: PopoverOptions): void; destroy(): void } {
  let options = initial;
  let shown = false;
  let placement: ReturnType<typeof placeMenu> | undefined;
  function sync(): void {
    if (options.open && !shown) {
      node.showPopover();
      shown = true;
      placement = placeMenu(node, {
        anchor: options.anchor,
        nested: false,
        matchWidth: options.matchWidth,
        flip: options.flip
      });
    } else if (!options.open && shown) {
      shown = false;
      node.hidePopover();
      placement?.destroy();
      placement = undefined;
    } else if (shown)
      placement?.update({
        anchor: options.anchor,
        nested: false,
        matchWidth: options.matchWidth,
        flip: options.flip
      });
  }
  function toggle(event: Event): void {
    const open = (event as ToggleEvent).newState === 'open';
    if (open !== shown) {
      shown = open;
      if (!open) {
        placement?.destroy();
        placement = undefined;
      }
      options.onchange(open);
    }
  }
  node.addEventListener('toggle', toggle);
  sync();
  return {
    update(next) {
      options = next;
      sync();
    },
    destroy() {
      node.removeEventListener('toggle', toggle);
      placement?.destroy();
      if (shown) node.hidePopover();
    }
  };
}
