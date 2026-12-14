// Re-export canonical components. Existing imports and public APIs remain valid.
export { default as Menu } from '../../menu/Menu.svelte';
export { default as MenuItem } from '../../menu/MenuItem.svelte';
export { default as MenuBar } from '../../menu/MenuBar.svelte';
export { default as MenuSeparator } from './MenuSeparator.svelte';
export { default as DropdownMenu } from './DropdownMenu.svelte';
export { default as ContextMenu } from './ContextMenu.svelte';
export type { MenuEntry, MenuDefinition } from '../../menu/types';
