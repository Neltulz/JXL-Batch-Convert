<script lang="ts">
  let { name }: { name: string } = $props();
</script>

<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
  {#if name === 'image'}<rect x="3" y="4" width="18" height="16" rx="2"/><circle cx="8" cy="9" r="1.5"/><path d="m3 17 5-5 4 4 3-3 6 5"/>
  {:else if name === 'folder'}<path d="M3 19V5h7l2 2h9v12z"/><path d="M12 10v6m-3-3h6"/>
  {:else if name === 'settings'}<circle cx="12" cy="12" r="3"/><path d="M19 12a7 7 0 0 0-.1-1l2-1.5-2-3.4-2.3.9a7 7 0 0 0-1.7-1L14.5 3h-4L10 6a7 7 0 0 0-1.7 1L6 6.1 4 9.5 6 11a7 7 0 0 0 0 2l-2 1.5 2 3.4 2.3-.9a7 7 0 0 0 1.7 1l.5 3h4l.4-3a7 7 0 0 0 1.7-1l2.4.9 2-3.4-2-1.5a7 7 0 0 0 0-1z"/>
  {:else if name === 'tools'}<path d="M14 6a5 5 0 0 0-6 6L3 17l4 4 5-5a5 5 0 0 0 6-6l-3 3-3-3z"/>
  {:else if name === 'encoder'}<rect x="5" y="5" width="14" height="14" rx="2"/><path d="M9 2v3m6-3v3M9 19v3m6-3v3M2 9h3m-3 6h3m14-6h3m-3 6h3M9 9h6v6H9z"/>
  {:else if name === 'import'}<path d="M12 3v12m-4-4 4 4 4-4M4 16v4h16v-4"/>
  {:else if name === 'save'}<path d="M5 3h12l3 3v15H4V3zM8 3v6h8V3M8 21v-8h8v8"/>
  {:else if name === 'remove'}<path d="M5 5l14 14M19 5 5 19"/>
  {:else if name === 'clear'}<path d="M4 7h16M9 4h6M6 7l1 13h10l1-13M10 10v7m4-7v7"/>
  {:else if name === 'stop'}<rect x="6" y="6" width="12" height="12" rx="1"/>
  {:else if name === 'file'}<path d="M6 3h8l4 4v14H6zM14 3v5h4M9 13h6m-6 4h6"/>
  {:else if name === 'data'}<path d="M3 19V5h7l2 2h9v12z"/><path d="M7 12h10m-10 3h7"/>
  {:else if name === 'reset'}<path d="M4 10a8 8 0 1 1 1 6M4 4v6h6"/>
  {:else if name === 'exit'}<path d="M10 4H5v16h5m4-4 4-4-4-4m4 4H9"/>
  {:else if name === 'zoom-in'}<circle cx="10" cy="10" r="6"/><path d="m15 15 5 5M10 7v6M7 10h6"/>
  {:else if name === 'zoom-out'}<circle cx="10" cy="10" r="6"/><path d="m15 15 5 5M7 10h6"/>
  {:else if name === 'zoom-reset'}<circle cx="10" cy="10" r="6"/><path d="m15 15 5 5M9 8l1-1v6m-2 0h4"/>
  {:else if name === 'theme'}<circle cx="12" cy="12" r="8"/><path d="M12 4v16a8 8 0 0 0 0-16z"/>
  {:else}<circle cx="12" cy="12" r="9"/><path d="M12 11v5m0-8h.01"/>{/if}
</svg>

<style>
  svg { width: 16px; height: 16px; display: block; }
</style>
