import type { Snippet } from 'svelte';

export type MenuEntry =
  | { kind: 'separator'; id: string }
  | {
      kind: 'item';
      id: string;
      label: string;
      disabled?: boolean;
      destructive?: boolean;
      checked?: boolean;
      selection?: 'checkbox' | 'radio';
      icon?: Snippet;
      shortcut?: string;
      action?: () => void;
      children?: MenuEntry[];
    };
export interface MenuDefinition {
  id: string;
  label: string;
  items: MenuEntry[];
}
