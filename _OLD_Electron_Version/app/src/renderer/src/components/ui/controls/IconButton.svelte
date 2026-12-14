<script lang="ts">
  import type { Snippet } from 'svelte';
  import type { ButtonProps } from './types';
  import Button from './Button.svelte';
  let {
    label,
    children,
    tooltip,
    variant = 'ghost',
    ...attributes
  }: Omit<ButtonProps, 'children' | 'iconOnly' | 'aria-label'> & {
    label: string;
    children: Snippet;
  } = $props();
</script>

<Button {...attributes} {variant} iconOnly aria-label={label} tooltip={tooltip ?? label}>
  <span class="icon" aria-hidden="true">{@render children()}</span>
</Button>

<style>
  .icon {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 16px;
    height: 16px;
  }
</style>
