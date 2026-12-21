<script lang="ts">
  import type { Settings } from '../../../../shared/types';
  import { defaultSettings } from '../../../../shared/settings';
  import { settingsGroupReset } from '../../../../shared/settings-group-reset';
  import SettingsGroup from '../ui/layout/SettingsGroup.svelte';
  import SettingsRow from '../ui/layout/SettingsRow.svelte';
  import PresetNumberField from '../ui/controls/PresetNumberField.svelte';
  let { settings, update }: { settings: Settings; update: (patch: Partial<Settings>) => void } =
    $props();
  const defaults = defaultSettings();
  const disk = [64, 128, 256, 512, 1024, 2048, 4096, 8192].map((size) => ({
    value: size,
    label: size >= 1024 ? `${size / 1024} GiB` : `${size} MiB`
  }));
  const memory = disk.filter((preset) => preset.value >= 128);
  const timeouts = [
    { value: 15, label: '15 minutes' },
    { value: 30, label: '30 minutes' },
    { value: 60, label: '1 hour' },
    { value: 120, label: '2 hours' },
    { value: 240, label: '4 hours' },
    { value: 480, label: '8 hours' },
    { value: 1440, label: '24 hours' }
  ];
</script>

<div class="groups">
  <SettingsGroup
    title="Disk and memory"
    onreset={settingsGroupReset(
      settings,
      defaults,
      ['minFreeDiskMiB', 'minFreeMemoryMiB', 'estimatedJobMemoryMiB'],
      update
    )}
  >
    <SettingsRow>
      <PresetNumberField
        label="Free disk reserve (MiB)"
        value={settings.minFreeDiskMiB}
        presets={disk}
        min={64}
        max={1048576}
        defaultValue={256}
        onchange={(minFreeDiskMiB) => update({ minFreeDiskMiB })}
        help={{
          heading: 'Free disk reserve',
          text: 'Space to keep free on the volumes used for temporary files and output. The app also accounts for estimated space needed by jobs.'
        }}
      />
    </SettingsRow>
    <SettingsRow>
      <PresetNumberField
        label="Free memory reserve (MiB)"
        value={settings.minFreeMemoryMiB}
        presets={memory}
        min={128}
        max={1048576}
        defaultValue={512}
        onchange={(minFreeMemoryMiB) => update({ minFreeMemoryMiB })}
        help={{
          heading: 'Free memory reserve',
          text: 'Memory to keep available when scheduling conversions. The app also accounts for estimated memory needed by jobs.'
        }}
      />
    </SettingsRow>
    <SettingsRow>
      <PresetNumberField
        label="Estimated memory per job (MiB)"
        value={settings.estimatedJobMemoryMiB}
        presets={memory}
        min={128}
        max={1048576}
        defaultValue={512}
        onchange={(estimatedJobMemoryMiB) => update({ estimatedJobMemoryMiB })}
        help={{
          heading: 'Estimated memory per job',
          text: 'A minimum estimate used to decide how many jobs can run. The app may estimate more for large inputs. This is not a hard memory limit.'
        }}
      />
    </SettingsRow>
  </SettingsGroup>
  <SettingsGroup
    title="Timeout"
    onreset={settingsGroupReset(settings, defaults, ['encoderTimeoutMinutes'], update)}
  >
    <SettingsRow>
      <PresetNumberField
        label="Encoder and cloud download timeout (minutes)"
        value={settings.encoderTimeoutMinutes}
        presets={timeouts}
        min={1}
        max={1440}
        defaultValue={120}
        onchange={(encoderTimeoutMinutes) => update({ encoderTimeoutMinutes })}
        help={{
          heading: 'Encoder and cloud download timeout',
          text: 'Maximum time allowed for each encoder process or cloud file download before it is stopped.'
        }}
      />
    </SettingsRow>
  </SettingsGroup>
</div>

<style>
  .groups {
    display: grid;
    gap: var(--section-space);
  }
</style>
