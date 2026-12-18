<script lang="ts">
  import type { AppInfo } from '../../../shared/types';
  import Dialog from './ui/overlays/Dialog.svelte';
  import Button from './ui/controls/Button.svelte';
  let { info, onclose }: { info: AppInfo; onclose: () => void } = $props();
  let dialog = $state<HTMLDialogElement>();
</script>

<Dialog open title={`${info.title} v${info.version}`} bind:element={dialog} {onclose}>
  <p>By Neil V. Moore</p>
  <p>JPEG XL conversion using libjxl.<br />Built with Tauri, Rust, Svelte, and TypeScript.</p>
  {#snippet footer()}<Button onclick={() => dialog?.close()}>Close</Button>{/snippet}
</Dialog>

<style>
  p {
    line-height: 1.6;
    color: var(--muted);
  }
</style>
