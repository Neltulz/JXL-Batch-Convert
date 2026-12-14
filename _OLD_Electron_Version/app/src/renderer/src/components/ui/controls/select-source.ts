import { isControlDisabled } from '../behaviors/disabled';
export interface SelectChoice {
  value: string;
  label: string;
  disabled: boolean;
  warning?: boolean;
  group?: string;
}
/** Read the native source so option snippets, optgroups and forms keep working. */
export function observeSelect(
  node: HTMLSelectElement,
  onchange: (choices: SelectChoice[], disabled: boolean) => void
): { refresh(): void; destroy(): void } {
  const refresh = (): void => {
    onchange(
      [...node.options].map((option) => {
        const group =
          option.parentElement instanceof HTMLOptGroupElement ? option.parentElement : undefined;
        return {
          value: option.value,
          label: option.getAttribute('label') ?? option.textContent?.trim() ?? '',
          disabled: option.disabled || !!group?.disabled,
          warning: option.hasAttribute('data-warning'),
          group: group?.label
        };
      }),
      isControlDisabled(node)
    );
    ancestors.disconnect();
    for (let parent = node.parentElement; parent; parent = parent.parentElement) {
      if (parent instanceof HTMLFieldSetElement)
        ancestors.observe(parent, { attributes: true, attributeFilter: ['disabled'] });
    }
  };
  const observer = new MutationObserver(refresh);
  observer.observe(node, { childList: true, subtree: true, attributes: true, characterData: true });
  const ancestors = new MutationObserver(refresh);
  refresh();
  return {
    refresh,
    destroy() {
      observer.disconnect();
      ancestors.disconnect();
    }
  };
}
