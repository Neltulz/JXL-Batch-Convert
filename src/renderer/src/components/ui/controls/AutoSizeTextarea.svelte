<script lang="ts">
  import { onMount, tick } from 'svelte';
  import type { HTMLTextareaAttributes } from 'svelte/elements';

  let { value = '', oninput, ...attributes }: HTMLTextareaAttributes & { value?: string } = $props();
  let textarea: HTMLTextAreaElement;

  function resize(): void {
    if (!textarea) return;
    textarea.style.height = '0px';
    const border = textarea.offsetHeight - textarea.clientHeight;
    textarea.style.height = `${textarea.scrollHeight + border}px`;
  }
  $effect(() => {
    value;
    void tick().then(resize);
  });
  onMount(() => {
    let width = -1;
    const observer = new ResizeObserver(([entry]) => {
      if (entry.contentRect.width !== width) {
        width = entry.contentRect.width;
        resize();
      }
    });
    observer.observe(textarea);
    return () => observer.disconnect();
  });
</script>

<textarea {...attributes} bind:this={textarea} {value} oninput={(event) => {
  resize();
  oninput?.(event);
}}></textarea>

<style>
  textarea {
    box-sizing: border-box;
    width: 100%;
    min-height: var(--control-height);
    padding: var(--control-padding-y) var(--control-padding-x);
    border: 1px solid var(--border);
    border-radius: 7px;
    background: var(--bg);
    color: var(--text);
    font: inherit;
    line-height: 1.4;
    resize: none;
    overflow: hidden;
    overflow-wrap: anywhere;
  }
  textarea:focus-visible {
    outline: 2px solid var(--accent);
    outline-offset: 2px;
  }
</style>
