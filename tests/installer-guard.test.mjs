import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync, mkdtempSync, mkdirSync, writeFileSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { spawn, spawnSync } from 'node:child_process';
import { once } from 'node:events';

const read = name => readFileSync(new URL('../src-tauri/' + name, import.meta.url), 'utf8');
const config = JSON.parse(read('tauri.prototype.conf.json'));
const nsis = config.bundle.windows.nsis;
const template = read(nsis.template);
const guard = read('nsis/batch-guard.nsh');

test('bundles offline support and registers fallback links for installed users', () => {
  const base = JSON.parse(read('tauri.conf.json'));
  assert.equal(base.bundle.resources['../SUPPORT.txt'], 'SUPPORT.txt');
  assert.equal(base.bundle.homepage, 'https://github.com/Neltulz/JXL-Batch-Convert');
  assert.match(template, /CreateShortcut "\$R6\\\$\{PRODUCTNAME\} - Help\.lnk" "\$INSTDIR\\SUPPORT\.txt"/);
  assert.match(template, /WriteINIStr "\$R6\\\$\{PRODUCTNAME\} - Website\.url"/);
  assert.match(template, /ReadINIStr \$0 "\$R6\\\$\{PRODUCTNAME\} - Website\.url"/);
  const support = readFileSync(new URL('../SUPPORT.txt', import.meta.url), 'utf8');
  assert.match(support, /github\.com\/Neltulz\/JXL-Batch-Convert\/releases/);
  assert.match(support, /github\.com\/Neltulz\/JXL-Batch-Convert\/issues/);
});

test('the shipped template guards every route to the previous uninstaller or installed files', () => {
  assert.equal(config.identifier, 'com.creepios.jxlbatchconvert.prototype');
  assert.equal(nsis.installMode, 'currentUser');
  assert.match(read(nsis.installerHooks), /!include ".*batch-guard\.nsh"/);
  assert.doesNotMatch(template, /!insertmacro CheckIfAppIsRunning/);
  const maintenance = template.split('reinst_uninstall:')[1].split('FunctionEnd')[0];
  assert.match(maintenance, /\$5 == "0\.2\.26"[\s\S]*\$5 != \$INSTDIR[\s\S]*Goto reinst_done/);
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
  assert.match(guard, /jxl_busy:\s+!insertmacro JxlGuardEnd[\s\S]*MB_RETRYCANCEL[\s\S]*IDRETRY jxl_again/);
});

test('the actual NSIS profile check distinguishes idle, busy and invalid profiles', { skip: process.platform !== 'win32' }, async () => {
  const root = mkdtempSync(join(tmpdir(), 'jxl-installer-guard-'));
  try {
    mkdirSync(join(root, 'valid'));
    writeFileSync(join(root, 'not-a-directory'), 'not a profile');
    const fixtureGuard = join(root, 'guard.nsh');
    writeFileSync(fixtureGuard, guard.replaceAll('$APPDATA', root));
    const script = join(root, 'test.nsi');
    const executable = join(root, 'test.exe');
    writeFileSync(script, `Unicode true
!include LogicLib.nsh
!include FileFunc.nsh
!define INSTALLMODE "currentUser"
!include "${fixtureGuard}"
Name "JXL guard test"
OutFile "${executable}"
SilentInstall silent
RequestExecutionLevel user
Section
  \${GetParameters} $R0
  \${GetOptions} $R0 "/PROFILE=" $R1
  !insertmacro JxlGuardProfile "$R1" $JxlReleaseLock
  \${If} $JxlReleaseLock != -1
    System::Call 'kernel32::CloseHandle(p $JxlReleaseLock)'
  \${EndIf}
  SetErrorLevel 0
  Quit
  jxl_busy:
  SetErrorLevel 11
  Quit
SectionEnd
`);
    const nsis = resolve('target/tool-cache/NSIS/makensis.exe');
    const compile = spawnSync(nsis, [script], { encoding: 'utf8', windowsHide: true });
    assert.equal(compile.status, 0, compile.stdout + compile.stderr);
    for (const [profile, expected] of [['valid', 0], ['missing', 0], ['not-a-directory', 11]]) {
      const run = spawnSync(executable, ['/S', `/PROFILE=${profile}`], { encoding: 'utf8', windowsHide: true });
      assert.equal(run.status, expected, `${profile}: ${run.error ?? run.stderr}`);
    }
    const lock = spawn('powershell.exe', ['-NoProfile', '-NonInteractive', '-Command',
      '$f = [IO.File]::Open($env:JXL_GUARD_TEST_LOCK, [IO.FileMode]::Open, [IO.FileAccess]::ReadWrite, [IO.FileShare]::None); [Console]::WriteLine("ready"); [Console]::ReadLine() | Out-Null; $f.Dispose()'],
      { env: { ...process.env, JXL_GUARD_TEST_LOCK: join(root, 'valid', 'batch-admission-v1.lock') }, windowsHide: true });
    try {
      const [ready] = await once(lock.stdout, 'data');
      assert.match(ready.toString(), /ready/);
      assert.equal(spawnSync(executable, ['/S', '/PROFILE=valid'], { windowsHide: true }).status, 11);
    } finally {
      lock.stdin.end('\n');
      await once(lock, 'exit');
    }
    assert.equal(spawnSync(executable, ['/S', '/PROFILE=valid'], { windowsHide: true }).status, 0);
  } finally {
    rmSync(root, { recursive: true, force: true });
  }
});
