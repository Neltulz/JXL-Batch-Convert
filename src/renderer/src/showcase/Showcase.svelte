<script lang="ts">
  import {
    Button,
    IconButton,
    TextInput,
    NumberInput,
    Checkbox,
    Select
  } from '../components/ui/controls';
  import { Field, Panel, ScrollArea, Separator, SplitPane } from '../components/ui/layout';
  import { Alert, Badge, EmptyState, ProgressBar, Spinner } from '../components/ui/feedback';
  import { Dialog, ConfirmDialog, Popover, Tooltip } from '../components/ui/overlays';
  import {
    MenuBar,
    DropdownMenu,
    ContextMenu,
    type MenuEntry,
    type MenuDefinition
  } from '../components/ui/menus';
  let text = $state('Screenshots');
  let effort = $state<number | undefined>(7);
  let selected = $state(false);
  let mixed = $state(true);
  let theme = $state('dark');
  let dialog = $state(false);
  let confirm = $state(false);
  let notice = $state(true);
  let message = $state('Ready');
  let size = $state(300);
  $effect(() => {
    document.documentElement.dataset.theme = theme;
  });
  const items: MenuEntry[] = $derived([
    {
      kind: 'item',
      id: 'add',
      label: 'Add images',
      icon: addIcon,
      shortcut: 'Ctrl+Shift+O',
      action: () => {
        message = 'Demo add action';
      }
    },
    { kind: 'separator', id: 'sep' },
    {
      kind: 'item',
      id: 'checks',
      label: 'Show notice',
      checked: notice,
      selection: 'checkbox',
      action: () => {
        notice = !notice;
      }
    },
    {
      kind: 'item',
      id: 'theme',
      label: 'Theme',
      children: ['dark', 'light', 'system'].map((value) => ({
        kind: 'item' as const,
        id: value,
        label: value,
        checked: value === theme,
        action: () => {
          theme = value;
        }
      }))
    },
    {
      kind: 'item',
      id: 'recursive',
      label: 'More',
      children: [
        {
          kind: 'item',
          id: 'nested',
          label: 'Nested submenu',
          children: [
            {
              kind: 'item',
              id: 'deep',
              label: 'Nested action',
              action: () => {
                message = 'Recursive menu action';
              }
            }
          ]
        }
      ]
    },
    { kind: 'item', id: 'disabled', label: 'Unavailable action', disabled: true }
  ]);
  const menus: MenuDefinition[] = $derived([
    { id: 'file', label: 'File', items },
    { id: 'view', label: 'View', items: [items[3]] }
  ]);
</script>

{#snippet addIcon()}<span aria-hidden="true">＋</span>{/snippet}
<div class="showcase">
  <header>
    <div>
      <h1>JXL UI library</h1>
      <p>Development-only examples. No files, jobs, or backend APIs are used.</p>
    </div>
    <Select
      aria-label="Showcase theme"
      bind:value={theme}
      options={[
        { value: 'dark', label: 'Dark' },
        { value: 'light', label: 'Light' },
        { value: 'system', label: 'System' }
      ]}
    />
  </header>
  <div class="grid">
    <Panel heading="Controls">
      <div class="stack">
        <div class="row">
          <Button
            onclick={() => {
              message = 'Button activated';
            }}
          >
            Default
          </Button><Button variant="primary">Primary</Button><Button
            variant="danger"
            onclick={() => {
              confirm = true;
            }}
          >
            Destructive
          </Button><Button disabled>Disabled</Button><Button busy>Working</Button><IconButton
            label="Add image"
            onclick={() => {
              message = 'Icon button activated';
            }}
          >
            ＋
          </IconButton>
        </div>
        <Field
          label="Subfolder name"
          hint="Text inputs expose native attributes and a bindable value."
        >
          {#snippet children(attributes)}<TextInput {...attributes} bind:value={text} />{/snippet}
        </Field>
        <Field label="Effort" hint="Clearing a number input produces undefined, not NaN.">
          {#snippet children(attributes)}<NumberInput
              {...attributes}
              min={1}
              max={10}
              bind:value={effort}
            />{/snippet}
        </Field>
        <Field label="Example validation" error="Choose a valid output folder.">
          {#snippet children(attributes)}<TextInput {...attributes} value="" />{/snippet}
        </Field>
        <div class="row">
          <Checkbox label="Selected option" bind:checked={selected} /><Checkbox
            label="Mixed selection"
            bind:indeterminate={mixed}
          /><Checkbox label="Disabled option" disabled />
        </div>
        <Separator /><span class="muted">Value: {text} · effort: {effort ?? 'empty'}</span>
      </div>
    </Panel>
    <Panel heading="Menus and overlays">
      <div class="stack">
        <MenuBar {menus} />
        <div class="row">
          <DropdownMenu label="Actions" {items} /><Popover label="Popover">
            <div class="stack">
              <strong>Local UI content</strong><TextInput
                aria-label="Popover field"
                placeholder="Native popover"
              />
            </div>
          </Popover><Tooltip text="Choose images without changing any files.">
            <Button>Tooltip trigger</Button>
          </Tooltip>
        </div>
        <ContextMenu label="Example context actions" {items}>
          <div class="context"><Button>Right-click here or press Shift+F10</Button></div>
        </ContextMenu>
        <div class="row">
          <Button
            onclick={() => {
              dialog = true;
            }}
          >
            Open dialog
          </Button><Button
            onclick={() => {
              confirm = true;
            }}
          >
            Confirm action
          </Button>
        </div>
        <p class="muted">
          Menu hover delay remains 500 ms. Arrow keys, typeahead, Escape and shortcuts use the
          existing menu primitives.
        </p>
      </div>
    </Panel>
    <Panel heading="Feedback">
      <div class="stack">
        {#if notice}<Alert
            title="Information"
            ondismiss={() => {
              notice = false;
            }}
          >
            This notice is local to the showcase.
          </Alert>{/if}<Alert tone="danger" title="Example error">
          The source image was preserved.
        </Alert>
        <div class="row">
          <Badge>Queued</Badge><Badge tone="success">Converted</Badge><Badge tone="danger">
            Failed
          </Badge><Spinner />
        </div>
        <ProgressBar label="Determinate example" value={45} /><ProgressBar
          label="Indeterminate example"
        /><EmptyState
          title="No images queued"
          description="Choose images or drop them onto the queue."
        />
      </div>
    </Panel>
    <Panel heading="Layout and reused resizing">
      <div class="split-demo">
        <SplitPane bind:secondSize={size} minFirst={160} minSecond={160}>
          {#snippet first()}<ScrollArea label="First example pane" maxHeight="180px">
              <p>First pane</p>
              {#each Array(12) as _, i}<p>Scrollable row {i + 1}</p>{/each}
            </ScrollArea>{/snippet}
          {#snippet second()}<div class="pane">Second pane<br />{size}px</div>{/snippet}
        </SplitPane>
      </div>
    </Panel>
  </div>
  <p role="status">{message}</p>
</div>
<Dialog bind:open={dialog} title="Native dialog">
  <p>Focus stays in the native modal dialog and returns to its opener when closed.</p>
  {#snippet footer()}<Button
      onclick={() => {
        dialog = false;
      }}
    >
      Close
    </Button>{/snippet}
</Dialog>
<ConfirmDialog
  bind:open={confirm}
  title="Example confirmation"
  message="This demonstration does not remove any files."
  confirmLabel="Continue"
  onconfirm={() => {
    message = 'Confirmed';
  }}
  oncancel={() => {
    message = 'Cancelled';
  }}
/>

<style>
  .showcase {
    box-sizing: border-box;
    height: 100dvh;
    overflow: auto;
    scrollbar-gutter: stable both-edges;
    padding: 24px;
  }
  header {
    display: flex;
    gap: 24px;
    align-items: start;
    justify-content: space-between;
    margin-bottom: 24px;
  }
  h1 {
    margin: 0;
    font-size: calc(12px * var(--text-scale, 1));
  }
  p {
    line-height: 1.6;
  }
  .grid {
    display: grid;
    grid-template-columns: repeat(2, minmax(0, 1fr));
    gap: 18px;
  }
  .stack {
    display: grid;
    gap: 16px;
  }
  .row {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 8px;
  }
  .muted {
    color: var(--muted);
    font-size: calc(12px * var(--text-scale, 1));
    margin: 0;
  }
  .context {
    padding: 16px;
    border: 1px dashed var(--border);
    border-radius: 6px;
  }
  .split-demo {
    height: 220px;
  }
  .pane {
    padding: 16px;
  }
  @media (max-width: 1000px) {
    .grid {
      grid-template-columns: 1fr;
    }
  }
</style>
