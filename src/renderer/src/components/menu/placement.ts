interface MenuPlacement {
  anchor: Pick<HTMLElement, 'getBoundingClientRect'>;
  nested: boolean;
  matchWidth?: boolean;
  flip?: boolean;
}
export function placeMenu(
  node: HTMLElement,
  initial: MenuPlacement
): { update(value: MenuPlacement): void; destroy(): void } {
  let options = initial;
  function position(): void {
    const anchor = options.anchor.getBoundingClientRect();
    if (options.matchWidth)
      node.style.minWidth = `${Math.min(anchor.width, window.innerWidth - 16)}px`;
    const rect = node.getBoundingClientRect();
    let left = options.nested ? anchor.right - 2 : anchor.left;
    if (options.nested) {
      const flipLeft = left + rect.width > window.innerWidth - 8 &&
        anchor.left > window.innerWidth - anchor.right;
      if (flipLeft) left = anchor.left - rect.width + 2;
      node.dataset.menuSide = flipLeft ? 'left' : 'right';
    }
    node.style.left = `${Math.max(8, Math.min(left, window.innerWidth - rect.width - 8))}px`;
    const below = anchor.bottom + (options.flip ? 4 : 0);
    const top =
      options.flip && below + rect.height > window.innerHeight - 8 && anchor.top >= rect.height + 12
        ? anchor.top - rect.height - 4
        : options.nested
          ? anchor.top - node.clientTop - ((node.firstElementChild as HTMLElement | null)?.offsetTop ?? 0)
          : below;
    node.style.top = `${Math.max(8, Math.min(top, window.innerHeight - rect.height - 8))}px`;
  }
  // Position before exposing the menu to hit testing. Its initial static
  // position must not overlap the trigger and accidentally activate an item.
  node.style.visibility = 'hidden';
  position();
  node.style.visibility = 'visible';
  const frame = requestAnimationFrame(position);
  window.addEventListener('resize', position);
  window.addEventListener('scroll', position, true);
  return {
    update(value) {
      options = value;
      position();
    },
    destroy() {
      cancelAnimationFrame(frame);
      window.removeEventListener('resize', position);
      window.removeEventListener('scroll', position, true);
    }
  };
}
