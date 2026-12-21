<script lang="ts">
  import type { AppInfo, HelpDestination } from '../../../shared/types';
  import Dialog from './ui/overlays/Dialog.svelte';
  import Button from './ui/controls/Button.svelte';
  let { info, onclose, onopen }: { info: AppInfo; onclose: () => void; onopen: (destination: HelpDestination) => void } = $props();
  let dialog = $state<HTMLDialogElement>();
</script>

<Dialog open title={`${info.title} v${info.version}`} bind:element={dialog} {onclose}>
  <p>By Neil V. Moore</p>
  <p>JPEG XL conversion using libjxl.<br />Built with Tauri, Rust, Svelte, and TypeScript.</p>
  <div class="links" aria-label="Help and support">
    <Button variant="ghost" onclick={() => onopen('releases')}>Check for updates</Button>
    <Button variant="ghost" onclick={() => onopen('issues')}>Report a problem or suggest an improvement</Button>
    <Button variant="ghost" onclick={() => onopen('project')}>Project website</Button>
  </div>
  {#snippet footer()}<Button onclick={() => dialog?.close()}>Close</Button>{/snippet}
</Dialog>

<style>
  p {
    line-height: 1.6;
    color: var(--muted);
  }
  .links { display: flex; flex-direction: column; align-items: flex-start; gap: 2px; }
</style>
