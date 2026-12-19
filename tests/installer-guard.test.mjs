import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';

const read = name => readFileSync(new URL('../src-tauri/' + name, import.meta.url), 'utf8');
const config = JSON.parse(read('tauri.prototype.conf.json'));
const nsis = config.bundle.windows.nsis;
const template = read(nsis.template);
const guard = read('nsis/batch-guard.nsh');

test('the shipped template guards every route to the previous uninstaller or installed files', () => {
  assert.equal(config.identifier, 'com.creepios.jxlbatchconvert.prototype');
  assert.equal(nsis.installMode, 'currentUser');
  assert.match(read(nsis.installerHooks), /!include ".*batch-guard\.nsh"/);
  assert.doesNotMatch(template, /!insertmacro CheckIfAppIsRunning/);
  const maintenance = template.split('reinst_uninstall:')[1].split('FunctionEnd')[0];
  assert.match(maintenance, /JxlGuardStart[\s\S]*ExecWait[\s\S]*ExecWait[\s\S]*JxlGuardEnd/);
  const install = template.split('Section Install')[1].split('SectionEnd')[0];
  assert.match(install, /JxlGuardStart[\s\S]*!insertmacro NSIS_HOOK_PREINSTALL[\s\S]*JxlGuardEnd/);
  const uninstall = template.split('Section Uninstall')[1].split('SectionEnd')[0];
  assert.match(uninstall, /JxlGuardStart[\s\S]*JxlGuardEnd[\s\S]*Delete "\$INSTDIR/);
});

test('the batch guard checks both profiles and requires interactive consent before termination', () => {
  const beforeKill = guard.split('nsis_tauri_utils::KillProcessCurrentUser')[0];
  assert.match(beforeKill, /JxlGuardProfile "\$\{BUNDLEID\}"/);
  assert.match(beforeKill, /JxlGuardProfile "com.creepios.jxlbatchconvert"/);
  assert.match(beforeKill, /batch-admission-v1\.lock", i 0x80000000, i 5, p 0, i 4, i 0x00200000/);
  assert.match(beforeKill, /IfSilent jxl_stop\s+StrCmp \$PassiveMode 1 jxl_stop\s+MessageBox MB_YESNO\|MB_DEFBUTTON2.*IDNO jxl_stop/);
  assert.match(guard, /jxl_stop:\s+SetErrorLevel 1\s+Quit/);
});
