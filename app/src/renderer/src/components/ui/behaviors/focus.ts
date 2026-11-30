export function restoreFocus(element: HTMLElement | null | undefined): void {
  if (element?.isConnected && !element.matches(':disabled')) element.focus({ preventScroll: true });
}
