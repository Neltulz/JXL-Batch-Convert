<script lang="ts">
  import type { Snippet } from 'svelte';
  let { children }: { children: Snippet } = $props();
</script>

<div class="responsive-field-group">{@render children()}</div>

<style>
  .responsive-field-group {
    container-type: inline-size;
    min-width: 0;
  }
</style>
