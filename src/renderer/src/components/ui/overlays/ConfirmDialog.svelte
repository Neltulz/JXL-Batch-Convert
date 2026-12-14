<script lang="ts">
  import Dialog from './Dialog.svelte';
  import Button from '../controls/Button.svelte';
  let {
    open = $bindable(false),
    title = 'Confirm',
    message,
    confirmLabel = 'Confirm',
    cancelLabel = 'Cancel',
    destructive = false,
    onconfirm,
    oncancel
  }: {
    open?: boolean;
    title?: string;
    message: string;
    confirmLabel?: string;
    cancelLabel?: string;
    destructive?: boolean;
    onconfirm?: () => void;
    oncancel?: () => void;
  } = $props();
  let dialog = $state<HTMLDialogElement>();
</script>

<Dialog
  bind:open
  bind:element={dialog}
  {title}
  onclose={(value) => (value === 'confirm' ? onconfirm?.() : oncancel?.())}
>
  <p>{message}</p>
  {#snippet footer()}<Button onclick={() => dialog?.close('cancel')}>{cancelLabel}</Button><Button
      variant={destructive ? 'danger' : 'primary'}
      onclick={() => dialog?.close('confirm')}
    >
      {confirmLabel}
    </Button>{/snippet}
</Dialog>

<style>
  p {
    margin: 0;
  }
</style>
