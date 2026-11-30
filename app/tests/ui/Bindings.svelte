<script lang="ts">
  import {
    TextInput,
    NumberInput,
    Checkbox,
    Select,
    Button
  } from '../../src/renderer/src/components/ui/controls';
  let name = $state('first');
  let count = $state<number | undefined>(2);
  let checked = $state(false);
  let mixed = $state(true);
  let choice = $state('a');
</script>

<TextInput aria-label="Name" bind:value={name} /><NumberInput
  aria-label="Count"
  bind:value={count}
/><Checkbox label="Select all" bind:checked bind:indeterminate={mixed} /><Select
  aria-label="Choice"
  bind:value={choice}
  options={[
    { value: 'a', label: 'A' },
    { value: 'b', label: 'B' }
  ]}
/>
<output>{name}|{count ?? 'empty'}|{checked}|{mixed}|{choice}</output>
<Button
  onclick={() => {
    name = 'reset';
    count = 9;
    checked = false;
    mixed = true;
    choice = 'a';
  }}
>
  Reset model
</Button>
