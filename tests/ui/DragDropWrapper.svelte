<script lang="ts">
  import { DragDropProvider } from '@dnd-kit/svelte';
  import type { Component } from 'svelte';
  let { component: ComponentUnderTest, componentProps }: { component: Component<any>; componentProps: Record<string, unknown> } = $props();
</script>

<DragDropProvider>
  <ComponentUnderTest {...componentProps} />
</DragDropProvider>
