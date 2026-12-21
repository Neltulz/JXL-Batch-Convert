import { flushSync, mount, unmount, createRawSnippet, type Component, type Snippet } from 'svelte';
import DragDropWrapper from './DragDropWrapper.svelte';
const instances: ReturnType<typeof mount>[] = [];
export function text(value: string): Snippet {
  return createRawSnippet(() => ({
    render: () => `<span>${value.replaceAll('&', '&amp;').replaceAll('<', '&lt;')}</span>`
  }));
}
export function render<Props extends Record<string, unknown>>(
  component: Component<Props>,
  props: Props
): HTMLDivElement {
  const target = document.createElement('div');
  document.body.append(target);
  flushSync(() => {
    instances.push(mount(component, { target, props }));
  });
  return target;
}
export function renderWithDragDrop<Props extends Record<string, unknown>>(
  component: Component<Props>, props: Props
): HTMLDivElement {
  return render(DragDropWrapper, { component, componentProps: props });
}
export async function cleanup(): Promise<void> {
  for (const instance of instances.splice(0)) await unmount(instance);
  document.body.replaceChildren();
}
export function clickDialogButton(root: HTMLElement, label: string): void {
  const button = [...root.querySelectorAll<HTMLButtonElement>('dialog[open] button')].find(
    (item) => item.textContent?.trim() === label
  );
  if (!button) throw new Error(`Missing dialog button: ${label}`);
  flushSync(() => button.click());
}
export function keyboard(node: HTMLElement, key: string, extra: KeyboardEventInit = {}): void {
  flushSync(() => {
    node.dispatchEvent(
      new KeyboardEvent('keydown', { key, bubbles: true, cancelable: true, ...extra })
    );
  });
}
export function installPopoverStub(): () => void {
  const prototype = HTMLElement.prototype;
  const oldShow = Object.getOwnPropertyDescriptor(prototype, 'showPopover');
  const oldHide = Object.getOwnPropertyDescriptor(prototype, 'hidePopover');
  const toggle = (node: HTMLElement, state: string): void => {
    const event = new Event('toggle');
    Object.defineProperty(event, 'newState', { value: state });
    node.dispatchEvent(event);
  };
  Object.defineProperty(prototype, 'showPopover', {
    configurable: true,
    value(this: HTMLElement) {
      this.dataset.testOpen = 'true';
      toggle(this, 'open');
    }
  });
  Object.defineProperty(prototype, 'hidePopover', {
    configurable: true,
    value(this: HTMLElement) {
      delete this.dataset.testOpen;
      toggle(this, 'closed');
    }
  });
  return () => {
    if (oldShow) Object.defineProperty(prototype, 'showPopover', oldShow);
    else Reflect.deleteProperty(prototype, 'showPopover');
    if (oldHide) Object.defineProperty(prototype, 'hidePopover', oldHide);
    else Reflect.deleteProperty(prototype, 'hidePopover');
  };
}
