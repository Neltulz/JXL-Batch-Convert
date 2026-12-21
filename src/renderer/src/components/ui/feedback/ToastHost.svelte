<script lang="ts">
  import { onMount } from 'svelte';
  import { toasts } from '../../../lib/toasts';

  let expanded = $state(false);
  let polite = $state('');
  let urgent = $state('');
  let politeSequence = $state(0);
  let urgentSequence = $state(0);
  const displayed = $derived(expanded ? $toasts.all : $toasts.visible);
  $effect(() => {
    const notice = $toasts.politeAnnouncement;
    if (notice && notice.sequence !== politeSequence) { polite = notice.message; politeSequence = notice.sequence; }
  });
  $effect(() => {
    const notice = $toasts.urgentAnnouncement;
    if (notice && notice.sequence !== urgentSequence) { urgent = notice.message; urgentSequence = notice.sequence; }
  });
  $effect(() => { if (!$toasts.pending) expanded = false; });
  onMount(() => {
    const sync = () => toasts.setPageHidden(document.hidden || !!document.querySelector('dialog[open]'));
    const observer = new MutationObserver(sync);
    observer.observe(document.body, { subtree: true, childList: true, attributes: true, attributeFilter: ['open'] });
    document.addEventListener('visibilitychange', sync);
    sync();
    return () => { observer.disconnect(); document.removeEventListener('visibilitychange', sync); toasts.releaseInteractionPauses(); };
  });
  function focusOut(event: FocusEvent, id: number): void {
    const container = event.currentTarget as HTMLElement;
    if (!(event.relatedTarget instanceof Node) || !container.contains(event.relatedTarget)) toasts.setPaused(id, 'focus', false);
  }
</script>

<section class="toast-region" aria-label="Notifications">
  <span class="announcement" aria-live="polite" aria-atomic="true">{#key politeSequence}{polite}{/key}</span>
  <span class="announcement" aria-live="assertive" aria-atomic="true">{#key urgentSequence}{urgent}{/key}</span>
  {#if $toasts.all.length}
    <div class="toast-stack">
      <ol aria-label="Current notifications">
        {#each displayed as item (item.id)}
          <!-- These events only pause the timeout; the buttons remain keyboard accessible. -->
          <!-- svelte-ignore a11y_no_noninteractive_element_interactions -->
          <li class="toast" data-tone={item.tone}
            onpointerenter={() => toasts.setPaused(item.id, 'pointer', true)}
            onpointerleave={() => toasts.setPaused(item.id, 'pointer', false)}
            onfocusin={() => toasts.setPaused(item.id, 'focus', true)}
            onfocusout={(event) => focusOut(event, item.id)}>
            <span class="icon" aria-hidden="true">{item.tone === 'error' ? '!' : item.tone === 'warning' ? '!' : item.tone === 'success' ? '✓' : 'i'}</span>
            <div class="content">
              <p>{item.message}</p>
              {#if item.count > 1}<small>Repeated {item.count} times</small>{/if}
              {#if item.actions.length}
                <div class="actions">
                  {#each item.actions as action}
                    <button type="button" disabled={action.disabled} onclick={action.action}>{action.label}</button>
                  {/each}
                </div>
              {/if}
            </div>
            {#if item.dismissible}<button class="dismiss" type="button" aria-label="Dismiss notification" onclick={() => toasts.dismiss(item.id, 'user')}><span aria-hidden="true">×</span></button>{/if}
          </li>
        {/each}
      </ol>
      {#if $toasts.pending}
        <button class="expand" type="button" aria-expanded={expanded} onclick={() => { expanded = !expanded; }}>
          {expanded ? 'Show fewer notifications' : `Show ${$toasts.pending} earlier ${$toasts.pending === 1 ? 'notification' : 'notifications'}`}
        </button>
      {/if}
    </div>
  {/if}
</section>

<style>
  .toast-region { position: fixed; z-index: 1000; top: 48px; right: 12px; width: min(440px, calc(100vw - 24px)); max-height: calc(100dvh - 64px); pointer-events: none; }
  .toast-stack { display: grid; gap: 6px; max-height: calc(100dvh - 64px); overflow-y: auto; scrollbar-gutter: stable; overscroll-behavior: contain; pointer-events: auto; }
  ol { display: grid; gap: 6px; margin: 0; padding: 0; list-style: none; }
  .toast { --toast-tone: var(--accent-secondary); display: flex; align-items: flex-start; gap: 9px; min-width: 0; padding: 10px; border: 1px solid var(--border); border-left: 3px solid var(--toast-tone); border-radius: 8px; color: var(--text); background: var(--panel); box-shadow: 0 8px 24px #0005; animation: toast-enter 150ms ease-out both; }
  .toast[data-tone='error'] { --toast-tone: var(--danger); }
  .toast[data-tone='warning'] { --toast-tone: var(--warning, #e6ad3c); }
  .toast[data-tone='success'] { --toast-tone: var(--success); }
  .icon { display: grid; place-items: center; flex: none; width: 20px; height: 20px; border-radius: 50%; color: var(--toast-tone); background: color-mix(in srgb, var(--toast-tone) 16%, transparent); font-weight: 700; }
  .content { flex: 1; min-width: 0; }
  p { margin: 0; line-height: 1.4; white-space: pre-wrap; overflow-wrap: anywhere; }
  small { color: var(--muted); }
  .dismiss { flex: none; display: grid; place-items: center; width: 24px; height: 24px; margin: -3px -3px 0 0; padding: 0; border: 0; background: transparent; font-size: 19px; line-height: 1; }
  .actions { display: flex; flex-wrap: wrap; gap: 5px; margin-top: 8px; }
  .actions button, .expand { min-height: 26px; padding: 3px 8px; }
  .expand { justify-self: end; color: var(--text); background: var(--panel); }
  .announcement { position: absolute; width: 1px; height: 1px; overflow: hidden; clip-path: inset(50%); white-space: nowrap; }
  @keyframes toast-enter { from { opacity: 0; transform: translateY(-5px); } to { opacity: 1; transform: none; } }
  @media (prefers-reduced-motion: reduce) { .toast { animation: none; } }
  :global(:root[data-reduce-motion='true']) .toast { animation: none; }
</style>
