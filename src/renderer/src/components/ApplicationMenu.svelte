<script lang="ts">
  import type { AppController } from '../lib/controller.svelte';
  import type { MenuDefinition } from './menu/types';
  import type { HelpDestination, Theme } from '../../../shared/types';
  import MenuBar from './menu/MenuBar.svelte';
  import MenuIcon from './menu/MenuIcon.svelte';
  import AboutDialog from './AboutDialog.svelte';
  import AppSettingsDialog from './AppSettingsDialog.svelte';
  import ConfirmDialog from './ui/overlays/ConfirmDialog.svelte';
  import { readOpenDialog, saveOpenDialog, type RestorableDialog } from '../lib/preferences/open-dialog';
  let { model, onclose }: { model: AppController; onclose?: () => void } = $props();
  let openDialog = $state<RestorableDialog | null>(readOpenDialog());
  let confirmReset = $state(false);
  let confirmImport = $state(false);
  function openHelp(destination: HelpDestination): void {
    void model.perform(() => window.desktop.openHelpLink(destination));
  }
  function setDialog(value: RestorableDialog | null): void {
    openDialog = value;
    saveOpenDialog(value);
  }
  const menus: MenuDefinition[] = $derived([
    {
      id: 'file',
      label: 'File',
      items: [
        {
          kind: 'item',
          id: 'add',
          icon: icon_add,
          label: 'Add images…',
          disabled: model.running || !model.ready,
          action: () => {
            void model.addFiles();
          }
        },
        {
          kind: 'item',
          id: 'folder',
          icon: icon_folder,
          label: 'Add folder...',
          disabled: model.running || !model.ready || model.scanning,
          action: () => {
            void model.addFolder();
          }
        },
        { kind: 'separator', id: 'file-input-separator' },
        {
          kind: 'item',
          id: 'preferences',
          icon: icon_preferences,
          label: 'Settings…',
          action: () => { setDialog('settings'); }
        },
        {
          kind: 'item',
          id: 'advanced',
          label: 'Advanced',
          icon: icon_advanced,
          children: [
            {
              kind: 'item',
              id: 'encoder',
              icon: icon_encoder,
              label: 'Select cjxl.exe…',
              disabled: model.running,
              action: () => {
                void model.selectEncoder();
              }
            },
            {
              kind: 'item',
              id: 'import',
              icon: icon_import,
              label: 'Import settings…',
              destructive: true,
              disabled: model.running,
              action: () => { confirmImport = true; }
            },
            {
              kind: 'item',
              id: 'settings',
              icon: icon_settings,
              label: 'Open settings file',
              action: () => {
                void model.perform(() => window.desktop.openSettings());
              }
            },
            {
              kind: 'item',
              id: 'userdata',
              icon: icon_userdata,
              label: 'Open user data folder',
              action: () => {
                void model.perform(() => window.desktop.openUserData());
              }
            },
            { kind: 'separator', id: 'advanced-reset-separator' },
            {
              kind: 'item',
              id: 'reset',
              icon: icon_reset,
              label: 'Reset settings',
              destructive: true,
              disabled: model.running,
              action: () => { confirmReset = true; }
            },
          ]
        },
        { kind: 'separator', id: 'file-exit-separator' },
        {
          kind: 'item',
          id: 'exit',
          icon: icon_exit,
          label: 'Exit',
          action: () => {
            if (onclose) onclose(); else void model.perform(() => window.desktop.close());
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
          icon: icon_zoom_in,
          label: 'Zoom in',
          shortcut: 'Ctrl + +',
          action: () => model.stepZoom(1)
        },
        {
          kind: 'item',
          id: 'zoom-out',
          icon: icon_zoom_out,
          label: 'Zoom out',
          shortcut: 'Ctrl + -',
          action: () => model.stepZoom(-1)
        },
        {
          kind: 'item',
          id: 'zoom-reset',
          icon: icon_zoom_reset,
          label: `Reset zoom to 100% (current ${model.settings.zoomPercent}%)`,
          shortcut: 'Ctrl + 0',
          action: () => model.setZoom(100)
        },
        { kind: 'separator', id: 'zoom-separator' },
        {
          kind: 'item',
          id: 'theme',
          icon: icon_theme,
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
        { kind: 'item', id: 'updates', label: 'Check for updates…', action: () => openHelp('releases') },
        { kind: 'item', id: 'feedback', label: 'Report a problem or suggest an improvement…', action: () => openHelp('issues') },
        { kind: 'item', id: 'website', label: 'Project website…', action: () => openHelp('project') },
        { kind: 'separator', id: 'help-about-separator' },
        {
          kind: 'item',
          id: 'about',
          icon: icon_about,
          label: 'About JXL Batch Convert…',
          action: () => {
            setDialog('about');
          }
        }
      ]
    }
  ]);
</script>

{#snippet icon_add()}<MenuIcon name="image" />{/snippet}
{#snippet icon_folder()}<MenuIcon name="folder" />{/snippet}
{#snippet icon_preferences()}<MenuIcon name="settings" />{/snippet}
{#snippet icon_encoder()}<MenuIcon name="encoder" />{/snippet}
{#snippet icon_import()}<MenuIcon name="import" />{/snippet}
{#snippet icon_settings()}<MenuIcon name="file" />{/snippet}
{#snippet icon_userdata()}<MenuIcon name="data" />{/snippet}
{#snippet icon_reset()}<MenuIcon name="reset" />{/snippet}
{#snippet icon_exit()}<MenuIcon name="exit" />{/snippet}
{#snippet icon_zoom_in()}<MenuIcon name="zoom-in" />{/snippet}
{#snippet icon_zoom_out()}<MenuIcon name="zoom-out" />{/snippet}
{#snippet icon_zoom_reset()}<MenuIcon name="zoom-reset" />{/snippet}
{#snippet icon_theme()}<MenuIcon name="theme" />{/snippet}
{#snippet icon_about()}<MenuIcon name="info" />{/snippet}
{#snippet icon_advanced()}<MenuIcon name="tools" />{/snippet}

<MenuBar {menus} compact />
{#if confirmImport}<ConfirmDialog
    open
    destructive
    title="Import settings?"
    message="Importing settings will replace your current settings. Choose a settings file to continue."
    confirmLabel="Choose settings file"
    oncancel={() => { confirmImport = false; }}
    onconfirm={() => { confirmImport = false; if (!model.running) void model.importSettings(); }}
  />{/if}
{#if confirmReset}<ConfirmDialog
    open
    destructive
    title="Reset all settings?"
    message="Reset all settings to their defaults? Your current settings will be lost."
    confirmLabel="Reset settings"
    oncancel={() => { confirmReset = false; }}
    onconfirm={() => { confirmReset = false; if (!model.running) void model.resetSettings(); }}
  />{/if}
{#if openDialog === 'about'}<AboutDialog
    info={model.info}
    onopen={openHelp}
    onclose={() => {
      setDialog(null);
    }}
  />{/if}

{#if openDialog === 'settings'}<AppSettingsDialog {model} onclose={() => { setDialog(null); }} />{/if}
