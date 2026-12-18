import { placeNumberFlyout, type NumberFlyoutPlacement } from './number-flyout-placement';

interface NumberFlyoutOptions {
  enabled: boolean;
  placement: NumberFlyoutPlacement;
}

/** Keep quiet number actions above scroll clipping without reserving layout space. */
export function numberFlyout(node: HTMLElement, initial: NumberFlyoutOptions) {
  const anchor = node.parentElement!;
  let { enabled, placement } = initial;
  let open = false;
  let anchorHovered = false;
  let flyoutHovered = false;
  let timer: ReturnType<typeof setTimeout> | undefined;
  let observer: ResizeObserver | undefined;

  function cancelHide(): void {
    clearTimeout(timer);
    timer = undefined;
  }
  function position(): void {
    const rect = anchor.getBoundingClientRect();
    node.style.height = `${rect.height}px`;
    const result = placeNumberFlyout(
      rect,
      { width: node.getBoundingClientRect().width, height: rect.height },
      { width: window.innerWidth, height: window.innerHeight },
      placement
    );
    anchor.dataset.numberFlyoutSide = result.side;
    node.style.left = `${result.left}px`;
    node.style.top = `${result.top}px`;
    node.style.setProperty('--flyout-arrow-x', `${result.arrowX}px`);
    node.style.setProperty('--flyout-arrow-y', `${result.arrowY}px`);
  }
  function hide(): void {
    cancelHide();
    delete node.dataset.closing;
    if (!open) return;
    open = false;
    observer?.disconnect();
    observer = undefined;
    document.removeEventListener('scroll', position, true);
    document.removeEventListener('pointerdown', outsidePointerDown, true);
    window.removeEventListener('resize', position);
    if (node.hasAttribute('popover')) node.hidePopover();
  }
  function show(): void {
    if (!enabled) return;
    delete anchor.dataset.instantDismiss;
    cancelHide();
    delete node.dataset.closing;
    if (open) return;
    node.showPopover();
    open = true;
    position();
    observer = new ResizeObserver(position);
    observer.observe(anchor);
    observer.observe(node);
    document.addEventListener('scroll', position, true);
    document.addEventListener('pointerdown', outsidePointerDown, true);
    window.addEventListener('resize', position);
  }
  function scheduleHide(): void {
    cancelHide();
    if (!open) return;
    timer = setTimeout(() => {
      if (anchorHovered || flyoutHovered || anchor.contains(document.activeElement)) return;
      node.dataset.closing = 'true';
      const duration = (document.documentElement.dataset.reduceMotion === 'true' || window.matchMedia?.('(prefers-reduced-motion: reduce)').matches) ? 0 : 150;
      if (duration === 0) hide();
      else timer = setTimeout(hide, duration);
    }, 500);
  }
  function outsidePointerDown(event: PointerEvent): void {
    const path = event.composedPath();
    if (!path.includes(anchor) && !path.includes(node)) {
      anchor.dataset.instantDismiss = 'true';
      if (document.activeElement instanceof HTMLElement && anchor.contains(document.activeElement))
        document.activeElement.blur();
      hide();
    }
  }
  const enterAnchor = (): void => {
    anchorHovered = true;
    show();
  };
  const leaveAnchor = (): void => {
    anchorHovered = false;
    scheduleHide();
  };
  const enterFlyout = (): void => {
    flyoutHovered = true;
    show();
  };
  const leaveFlyout = (): void => {
    flyoutHovered = false;
    scheduleHide();
  };
  const keydown = (event: KeyboardEvent): void => {
    if (enabled && open && event.key === 'Escape') {
      event.preventDefault();
      if (node.contains(document.activeElement)) anchor.querySelector('input')?.focus();
      hide();
    }
  };
  anchor.addEventListener('pointerenter', enterAnchor);
  anchor.addEventListener('pointerleave', leaveAnchor);
  anchor.addEventListener('focusin', show);
  anchor.addEventListener('focusout', scheduleHide);
  anchor.addEventListener('keydown', keydown);
  node.addEventListener('pointerenter', enterFlyout);
  node.addEventListener('pointerleave', leaveFlyout);

  return {
    update(next: NumberFlyoutOptions): void {
      ({ enabled, placement } = next);
      if (!enabled) hide();
      else if (open) position();
    },
    destroy(): void {
      hide();
      delete anchor.dataset.numberFlyoutSide;
      delete anchor.dataset.instantDismiss;
      anchor.removeEventListener('pointerenter', enterAnchor);
      anchor.removeEventListener('pointerleave', leaveAnchor);
      anchor.removeEventListener('focusin', show);
      anchor.removeEventListener('focusout', scheduleHide);
      anchor.removeEventListener('keydown', keydown);
      node.removeEventListener('pointerenter', enterFlyout);
      node.removeEventListener('pointerleave', leaveFlyout);
    }
  };
}
