<script lang="ts">
  import { onDestroy } from 'svelte';
  import type { AppController } from '../lib/controller.svelte';
  import { backendMigrationComplete } from '../lib/migration-status';
  import { toasts } from '../lib/toasts';
  import ToastHost from './ui/feedback/ToastHost.svelte';

  let { model, sessionFailed, onRetrySession }: {
    model: AppController;
    sessionFailed: boolean;
    onRetrySession: () => void;
  } = $props();

  $effect(() => {
    const message = model.error;
    const revision = model.errorRevision;
    if (message && !(sessionFailed && message.startsWith('Could not restore the conversion session.'))) {
      toasts.show({ key: 'app-error', message, tone: 'error', onDismiss: () => {
        if (model.error === message && model.errorRevision === revision) model.error = '';
      } });
    } else toasts.dismissKey('app-error');
  });
  $effect(() => {
    if (sessionFailed) toasts.upsert({
      key: 'session-failed', tone: 'error', dismissible: false,
      message: 'Could not restore the conversion session. Retry before starting or changing the queue.',
      actions: [{ label: 'Retry session restoration', action: onRetrySession }]
    });
    else toasts.dismissKey('session-failed');
  });
  $effect(() => {
    if (backendMigrationComplete && model.ready && !model.info.encoderExists) toasts.upsert({
      key: 'encoder-unavailable', tone: 'warning', dismissible: false,
      message: 'The encoder is unavailable or needs authorization. Select it again or use the bundled encoder.',
      actions: [
        { label: 'Select encoder…', action: () => { void model.selectEncoder(); } },
        { label: 'Use bundled encoder', disabled: !model.info.bundledEncoderPath, action: () => { void model.useBundledEncoder(); } }
      ]
    });
    else toasts.dismissKey('encoder-unavailable');
  });
  $effect(() => {
    if (!backendMigrationComplete) toasts.upsert({ key: 'migration', tone: 'warning', dismissible: false,
      message: 'Tauri migration in progress. Conversion and file operations are unavailable; use the Electron version for work.' });
    else toasts.dismissKey('migration');
    if (!backendMigrationComplete && model.info.warning) toasts.upsert({ key: 'migration-warning', tone: 'warning', dismissible: false, message: model.info.warning });
    else toasts.dismissKey('migration-warning');
  });
  onDestroy(() => {
    for (const key of ['app-error', 'session-failed', 'encoder-unavailable', 'migration', 'migration-warning']) toasts.dismissKey(key);
  });
</script>

<ToastHost />
