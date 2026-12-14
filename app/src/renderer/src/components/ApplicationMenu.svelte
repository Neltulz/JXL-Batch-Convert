<script lang="ts">
  import type { AppController } from '../lib/controller.svelte';
  import type { MenuDefinition } from './menu/types';
  import type { Theme } from '../../../shared/types';
  import MenuBar from './menu/MenuBar.svelte';
  import AboutDialog from './AboutDialog.svelte';
  let { model }: { model: AppController } = $props();
  let about = $state(false);
  const menus: MenuDefinition[] = $derived([
    {
      id: 'file',
      label: 'File',
      items: [
        {
          kind: 'item',
          id: 'add',
          label: 'Add images…',
          disabled: model.running || !model.ready,
          action: () => {
            void model.addFiles();
          }
        },
        {
          kind: 'item',
          id: 'folder',
          label: 'Add folder...',
          disabled: model.running || !model.ready || model.scanning,
          action: () => {
            void model.addFolder();
          }
        },
        { kind: 'separator', id: 'file-input-separator' },
        {
          kind: 'item',
          id: 'encoder',
          label: 'Select cjxl.exe…',
          disabled: model.running,
          action: () => {
            void model.selectEncoder();
          }
        },
        {
          kind: 'item',
          id: 'import',
          label: 'Import settings…',
          disabled: model.running,
          action: () => {
            void model.importSettings();
          }
        },
        {
          kind: 'item',
          id: 'settings',
          label: 'Open settings file',
          action: () => {
            void model.perform(() => window.desktop.openSettings());
          }
        },
        {
          kind: 'item',
          id: 'userdata',
          label: 'Open user data folder',
          action: () => {
            void model.perform(() => window.desktop.openUserData());
          }
        },
        { kind: 'separator', id: 'file-exit-separator' },
        {
          kind: 'item',
          id: 'reset',
          label: 'Reset settings',
          disabled: model.running,
          action: () => {
            void model.resetSettings();
          }
        },
        {
          kind: 'item',
          id: 'exit',
          label: 'Exit',
          action: () => {
            void model.perform(() => window.desktop.close());
          }
        }
      ]
    },
    {
      id: 'view',
      label: 'View',
      items: [
        {
          kind: 'item',
          id: 'zoom-in',
          label: 'Zoom in (Ctrl + +)',
          action: () => model.stepZoom(1)
        },
        {
          kind: 'item',
          id: 'zoom-out',
          label: 'Zoom out (Ctrl + -)',
          action: () => model.stepZoom(-1)
        },
        {
          kind: 'item',
          id: 'zoom-reset',
          label: `Actual size (${model.settings.zoomPercent}%) (Ctrl + 0)`,
          action: () => model.setZoom(100)
        },
        { kind: 'separator', id: 'zoom-separator' },
        {
          kind: 'item',
          id: 'theme',
          label: 'Theme',
          children: (['dark', 'light', 'system'] as Theme[]).map((theme) => ({
            kind: 'item' as const,
            id: `theme-${theme}`,
            label: theme === 'system' ? 'Use system theme' : theme === 'dark' ? 'Dark' : 'Light',
            checked: model.settings.theme === theme,
            action: () => model.updateSettings({ ...model.settings, theme })
          }))
        }
      ]
    },
    {
      id: 'help',
      label: 'Help',
      items: [
        {
          kind: 'item',
          id: 'about',
          label: 'About JXL Batch Convert…',
          action: () => {
            about = true;
          }
        }
      ]
    }
  ]);
</script>

<MenuBar {menus} compact />
{#if about}<AboutDialog
    info={model.info}
    onclose={() => {
      about = false;
    }}
  />{/if}
