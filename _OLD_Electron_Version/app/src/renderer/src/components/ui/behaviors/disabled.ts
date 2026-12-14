/** Includes inherited fieldset disabling and its first-legend exception. */
export function isControlDisabled(
  node: HTMLInputElement | HTMLSelectElement | HTMLButtonElement
): boolean {
  if (node.disabled || node.matches(':disabled')) return true;
  for (let parent = node.parentElement; parent; parent = parent.parentElement) {
    if (parent instanceof HTMLFieldSetElement && parent.disabled) {
      const legend = [...parent.children].find((child) => child instanceof HTMLLegendElement);
      if (!legend?.contains(node)) return true;
    }
  }
  return false;
}
