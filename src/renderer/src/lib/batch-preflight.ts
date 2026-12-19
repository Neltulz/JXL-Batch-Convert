import type { AppInfo, ConversionResult, EncoderCapabilityInfo, FileDetails, InputFile, Settings } from '../../../shared/types';
import { duplicateOutputs } from './preflight-output';
import { admissionIssue, formatIssue, sourceIssue } from './preflight-formats';

type Issue = { path: string; reason: string; category: 'Needs review' | 'Unsupported' };
export interface BatchPreflight {
  checkingPublication?: boolean;
  ready: number;
  uninspected: number;
  review: number;
  unsupported: number;
  excluded: number;
  issues: Issue[];
  blockers: string[];
  originals: string[];
  output: string;
  encoderWarning?: string;
}

function originals(s: Settings): string[] {
  const folder = s.protectedOriginalDestination === 'custom' ? s.protectedCustomSubfolder : s.originalSubfolder;
  const protectedAction = s.protectedOriginalAction;
  if (s.originalAction === 'keep' && (!s.protectOriginals || protectedAction === 'keep'))
    return ['Keep all originals in place.'];
  const lines = [{
    keep: 'Keep eligible originals in place.',
    move: `Move eligible originals to “${s.originalSubfolder}” under each input folder.`,
    recycle: 'Send eligible originals to the Recycle Bin. Restored files go to a separate folder beside the source.',
    delete: 'Permanently delete eligible originals.'
  }[s.originalAction]];
  if (s.originalAction !== 'keep') {
    lines.push('Exactly reconstructable JPEGs and supported static PNGs and TIFFs qualify after verification of image data and metadata.');
    lines.push(s.assumeUntaggedSrgb && s.allowAssumedSrgbOriginalActions
      ? 'Untagged PNG, BMP, GIF, WebP, TGA and TIFF can also qualify. Their original color space is assumed to be sRGB.'
      : 'Untagged images that rely on an sRGB assumption stay protected.');
  }
  if (s.protectOriginals) {
    if (protectedAction === 'archive')
      lines.push(`Archive eligible protected files in ${s.protectedOriginalDestination === 'input' ? 'the input folder' : '“' + folder + '”'} and retain the originals.`);
    else if (protectedAction === 'move' && s.protectedOriginalDestination !== 'input')
      lines.push(`Move eligible protected originals to “${folder}”.`);
    else lines.push('Keep protected originals in place for review.');
  }
  if (s.keepOriginalIfNotSmaller) lines.push('Keep the original in place unless the output is smaller when deleting, recycling, or archiving. Moving originals is not affected.');
  return lines;
}

function output(s: Settings): string {
  const folder = s.outputMode === 'original' ? 'Each input folder' :
    s.outputMode === 'specific' ? s.outputDir || 'No folder selected' : `“${s.subfolder}” under each input folder`;
  const collision = {
    skip: 'Skip existing outputs.', overwrite: 'Overwrite existing outputs.',
    'rename-old': 'Rename the existing output.', 'rename-new': 'Give the new output a different name if needed.'
  }[s.existingAction];
  return `${folder}. ${collision ?? 'Choose how to handle existing outputs.'}`;
}

interface PreflightContext {
  statuses: Record<string, string>;
  results: Record<string, ConversionResult>;
  recovered: ReadonlySet<string>;
  registryState: AppInfo['recoveryRegistryState'];
  inspected: WeakMap<InputFile, FileDetails>;
  encoderExists: boolean;
  capabilities: EncoderCapabilityInfo | null;
}

export function summarizeBatch(candidates: InputFile[], s: Settings, context: PreflightContext): BatchPreflight {
  const { statuses, results, recovered, inspected, encoderExists, capabilities } = context;
  const issues: Issue[] = [];
  const conflicts: Issue[] = [];
  const blockers = new Set<string>();
  let uninspected = 0, ready = 0, review = 0, unsupported = 0, excluded = 0;
  if (!encoderExists) blockers.add('Select an available encoder.');
  if (!['skip', 'rename-new', 'overwrite', 'rename-old'].includes(s.existingAction))
    blockers.add('Choose a supported action for existing outputs.');
  if (s.outputMode === 'specific' && !s.outputDir.trim()) blockers.add('Choose an output folder.');
  if (s.noise && (s.mathMode !== 'vardct' || s.distance <= 0 || s.noiseIso <= 0))
    blockers.add('Photon noise needs VarDCT, a distance above 0, and an ISO above 0.');
  if (!s.protectOriginals && s.originalAction !== 'keep')
    blockers.add('Enable original protection or choose Keep originals.');
  const unsafeRecovery = s.existingAction !== 'rename-new' || s.originalAction !== 'keep' ||
    !s.protectOriginals || s.protectedOriginalAction !== 'keep';
  if (unsafeRecovery && context.registryState && context.registryState !== 'fresh')
    blockers.add('Recovery history is unverified. Choose Rename new, enable protection and select Keep for both original actions.');
  const uncertainResult = (file: InputFile) => results[file.id]?.reviewIssue === 'output-uncertain';
  const duplicates = duplicateOutputs(candidates.filter(file => !uncertainResult(file)), s);
  for (const file of candidates) {
    const result = results[file.id];
    if (uncertainResult(file)) {
      excluded++;
      review++;
      issues.push({ path: file.path, category: 'Needs review', reason: 'This file will be skipped. Check its output in Recovery before retrying.' });
      continue;
    }
    const details = inspected.get(file);
    if (!details) uninspected++;
    const blocked = duplicates.has(file.id)
      ? 'Duplicate planned output. Choose Rename new, change the naming settings or remove conflicting files.'
      : unsafeRecovery && recovered.has(file.id)
      ? 'Recovered files require Rename new, protection enabled and Keep for both original actions.'
      : admissionIssue(file, s);
    if (blocked) blockers.add('Resolve the marked batch conflicts below before continuing.');
    const conflict = blocked ?? formatIssue(file, s, details);
    const previous = ['needs-review', 'error'].includes(statuses[file.id])
      ? result?.message || 'Check the previous result before retrying.' : undefined;
    const inspection = details?.metadataError ? 'Could not read file details. ' + details.metadataError : undefined;
    const reason = [inspection, sourceIssue(file, s, details) ?? previous].filter(Boolean).join(' ');
    if (conflict) {
      unsupported++;
      const group = blocked ? conflicts : issues;
      group.push({
        path: file.path,
        category: 'Unsupported',
        reason: (blocked ? 'Batch conflict. ' : '') + conflict + (reason ? ' ' + reason : '')
      });
    } else if (reason) {
      review++;
      issues.push({ path: file.path, category: 'Needs review', reason });
    } else ready++;
  }
  if (excluded === candidates.length) blockers.add('Check these files’ outputs in Recovery before retrying.');
  if (candidates.length - excluded > 10000) blockers.add('Reduce the batch to 10,000 files or fewer.');
  const missing: string[] = [];
  if (capabilities?.encoderPath === s.cjxlPath) {
    const check = (active: boolean, option: string, label: string) => {
      if (active && !capabilities.supportedOptions.includes(option)) missing.push(label);
    };
    check(s.progressive, '--progressive', 'progressive encoding');
    check(s.progressive && s.groupOrder !== 'auto', '--group_order', 'group order');
    check(s.fasterDecoding !== 0, '--faster_decoding', 'faster decoding');
    check(s.alphaDistance !== 0, '--alpha_distance', 'alpha distance');
    check(!s.keepInvisible, '--keep_invisible', 'invisible RGB handling');
    check(s.buffering !== 'auto', '--buffering', 'buffering');
    check(s.noise, '--photon_noise_iso', 'photon noise');
    check(s.outputBitDepth !== 'auto', '--override_bitdepth', 'output bit depth');
  }
  const encoderWarning = missing.length
    ? 'Encoder support is unconfirmed for ' + missing.join(', ') + '. Reset these options in Encoding or select another encoder.'
    : undefined;
  return {
    ready, uninspected, review, unsupported, excluded, issues: conflicts.concat(issues), encoderWarning,
    blockers: [...blockers], originals: originals(s), output: output(s)
  };
}
