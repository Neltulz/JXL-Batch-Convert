import { afterEach, expect, it, vi } from 'vitest';
import { flushSync } from 'svelte';
import ElectronHistoryPreview from '../../src/renderer/src/components/files/ElectronHistoryPreview.svelte';
import { defaultSettings } from '../../src/shared/settings';
import { cleanup, render } from './helpers';

afterEach(async () => { await cleanup(); Reflect.deleteProperty(window, 'desktop'); });

it('opens an explicitly requested, unverified read-only preview without actions', async () => {
  const previewElectronHistory = vi.fn(async () => ({
    profilePath: 'C:\\Electron', consistency: 'unverifiedConcurrentWriter', selectionIsNotComprehensive: true,
    settings: defaultSettings(), queues: [{ sourcePath: 'C:\\Electron\\batch-queue.json', archived: false, unverifiedResultCount: 1, entries: [{ id:'id', path:'C:\\source.png', state:'pending', disposition:'identityUnverified', reviewIssue:null }] }],
    originalReviews: [{ id:'review', fileId:'file', sourcePath:'C:\\source.png', outputPath:'C:\\out.jxl', destinationPath:null, stagingPath:null, conversion:'committed', action:'move', phase:'action-intent', recordedStatus:'pending', message:'Interrupted', reasons:['layers'], dismissed:false, identityUnverified:true }],
    issues:[{ name:'fragment.tmp', message:'Retained for review.' }]
  }));
  const startBatch=vi.fn(); const reviewOriginal=vi.fn(); const saveSettings=vi.fn();
  Object.defineProperty(window, 'desktop', { configurable:true, value:{previewElectronHistory,startBatch,reviewOriginal,saveSettings} });
  const root=render(ElectronHistoryPreview, {});
  expect(previewElectronHistory).not.toHaveBeenCalled();
  const button=[...root.querySelectorAll('button')].find((node)=>node.textContent?.includes('Preview Electron history'))!;
  flushSync(()=>button.click());
  await vi.waitFor(()=>expect(root.textContent).toContain('consistency is unverified'));
  expect(previewElectronHistory).toHaveBeenCalledTimes(1);
  const open=(label:string)=>{const node=[...root.querySelectorAll<HTMLElement>('[role="button"]')].find((item)=>item.textContent?.includes(label)); expect(node).toBeDefined(); flushSync(()=>node!.click());};
  open('Original-file records'); open('Uninspected or unreadable entries');
  expect(root.textContent).toContain('C:\\source.png');
  expect(root.textContent).toContain('identity unverified');
  expect(root.textContent).toContain('fragment.tmp');
  expect(root.textContent).not.toContain('Delete original');
  expect(startBatch).not.toHaveBeenCalled(); expect(reviewOriginal).not.toHaveBeenCalled(); expect(saveSettings).not.toHaveBeenCalled();
});

it('shows selection errors without hiding them', async () => {
  Object.defineProperty(window, 'desktop', { configurable:true, value:{previewElectronHistory:vi.fn(async()=>{throw 'Profile is unreadable.';})} });
  const root=render(ElectronHistoryPreview, {});
  flushSync(()=>root.querySelector<HTMLButtonElement>('button')!.click());
  await vi.waitFor(()=>expect(root.querySelector('[role="alert"]')?.textContent).toContain('Profile is unreadable.'));
});

it('imports only after a click and describes create-only safe defaults', async () => {
  const safe={...defaultSettings(),originalAction:'keep' as const,protectedOriginalAction:'keep' as const,protectOriginals:true,existingAction:'rename-new' as const};
  const previewElectronHistory=vi.fn(async()=>({profilePath:'C:\\Electron',consistency:'unverifiedConcurrentWriter',selectionIsNotComprehensive:true,settings:defaultSettings(),settingsToken:'opaque-token',queues:[],originalReviews:[],issues:[]}));
  const importPreviewedElectronSettings=vi.fn(async()=>safe); const onimport=vi.fn();
  Object.defineProperty(window,'desktop',{configurable:true,value:{previewElectronHistory,importPreviewedElectronSettings}});
  const root=render(ElectronHistoryPreview,{onimport});
  flushSync(()=>root.querySelector<HTMLButtonElement>('button')!.click());
  await vi.waitFor(()=>expect(root.textContent).toContain('Saved settings'));
  const trigger=[...root.querySelectorAll<HTMLElement>('[role="button"]')].find((node)=>node.textContent?.includes('Saved settings'))!;
  flushSync(()=>trigger.click());
  expect(root.textContent).toContain('Existing Tauri settings are never replaced');
  expect(root.textContent).toContain('keeps originals');
  expect(importPreviewedElectronSettings).not.toHaveBeenCalled();
  const button=[...root.querySelectorAll('button')].find((node)=>node.textContent?.includes('Import these settings'))!;
  flushSync(()=>button.click());
  await vi.waitFor(()=>expect(root.textContent).toContain('Settings imported'));
  expect(importPreviewedElectronSettings).toHaveBeenCalledWith('opaque-token');
  expect(onimport).toHaveBeenCalledWith(safe);
  expect(root.textContent).not.toContain('Import these settings');
});

it('consumes the displayed token after a failed import', async () => {
  const previewElectronHistory=vi.fn(async()=>({profilePath:'C:\\Electron',consistency:'unverifiedConcurrentWriter',selectionIsNotComprehensive:true,settings:defaultSettings(),settingsToken:'stale-token',queues:[],originalReviews:[],issues:[]}));
  const importPreviewedElectronSettings=vi.fn(async()=>{throw 'Settings changed; choose the folder again.';});
  Object.defineProperty(window,'desktop',{configurable:true,value:{previewElectronHistory,importPreviewedElectronSettings}});
  const root=render(ElectronHistoryPreview,{}); flushSync(()=>root.querySelector<HTMLButtonElement>('button')!.click());
  await vi.waitFor(()=>expect(root.textContent).toContain('Saved settings'));
  const trigger=[...root.querySelectorAll<HTMLElement>('[role="button"]')].find((node)=>node.textContent?.includes('Saved settings'))!; flushSync(()=>trigger.click());
  const button=[...root.querySelectorAll('button')].find((node)=>node.textContent?.includes('Import these settings'))!; flushSync(()=>button.click());
  await vi.waitFor(()=>expect(root.querySelector('[role="alert"]')?.textContent).toContain('Settings changed'));
  expect(root.textContent).not.toContain('Import these settings');
});
