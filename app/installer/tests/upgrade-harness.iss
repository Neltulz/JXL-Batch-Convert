; This executable exits from InitializeSetup, before installing anything.
; All registry, process, prompt and uninstall operations below are test doubles.
#define UpgradeTest
#define AppVersion "0.2.1"
[Setup]
AppName=JXL Installer Tests
AppVersion=1
DefaultDirName={tmp}\unused-jxl-installer-test
CreateAppDir=no
Uninstallable=no
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
OutputDir={#TestOutput}
OutputBaseFilename=upgrade-harness
Compression=none

[Code]
var
  Installed, DuplicateView, UninstallerExists, StartWorks, KeepKey, RestartChanged, StartDuringPrompt: Boolean;
  Root, Choice, ExitStatus, Calls, Prompts, RunningState, CloseChoice, Passed: Integer;
  RegisteredCommand: String;

function PreviousInstallValue(RootKey: Integer; const Key, Name: String; var Value: String): Boolean;
begin
  Result := True;
  if Name = 'DisplayVersion' then Value := '0.2.0'
  else Value := RegisteredCommand;
end;

function PreviousInstallExists(RootKey: Integer; const Key: String): Boolean;
begin
  Result := Installed and ((RootKey = Root) or (DuplicateView and (RootKey = HKCU32)));
end;

function PreviousUninstallerExists(const Filename: String): Boolean;
begin
  if Filename <> 'C:\Example App\unins000.exe' then RaiseException('Uninstaller path parsing failed');
  Result := UninstallerExists;
end;

function AskRemovePrevious(const Version: String): Integer;
begin
  Prompts := Prompts + 1;
  if StartDuringPrompt then RunningState := 1;
  Result := Choice;
end;

function RunPreviousUninstaller(const Filename: String; var ExitCode: Integer): Boolean;
begin
  if RunningState <> 0 then RaiseException('Uninstall attempted while app is running');
  Calls := Calls + 1;
  ExitCode := ExitStatus;
  Result := StartWorks;
  if Result and (ExitCode = 0) and not KeepKey then Installed := False;
end;

function PreviousPendingOperations: String;
begin
  Result := 'before';
  if RestartChanged and (Calls > 0) then Result := 'after';
end;

function ApplicationRunningState: Integer;
begin
  Result := RunningState;
end;

function AskCloseRunningApplication: Integer;
begin
  Result := CloseChoice;
  if Result = IDRETRY then RunningState := 0;
end;

#include "..\running-application.iss"
#include "..\previous-installation.iss"

procedure ResetScenario;
begin
  Installed := True; DuplicateView := False; UninstallerExists := True;
  StartWorks := True; KeepKey := False; RestartChanged := False;
  StartDuringPrompt := False;
  Root := HKCU64; Choice := IDYES; ExitStatus := 0;
  Calls := 0; Prompts := 0; RunningState := 0; CloseChoice := IDRETRY;
  RegisteredCommand := '"C:\Example App\unins000.exe"';
  SetArrayLength(HandledPreviousUninstallers, 0);
end;

procedure AssertScenario(Condition: Boolean; const Name: String);
begin
  if not Condition then RaiseException('FAIL: ' + Name);
  Passed := Passed + 1;
end;

function InitializeSetup: Boolean;
var
  Message: String;
  Restart: Boolean;
  I: Integer;
  Roots: array[0..3] of Integer;
begin
  Result := False;
  Passed := 0;
  try
    ResetScenario; Installed := False; Restart := False;
    Message := PreparePreviousInstallations(Restart);
    AssertScenario((Message = '') and (Prompts = 0) and (Calls = 0), 'fresh install');

    Roots[0] := HKCU64; Roots[1] := HKCU32; Roots[2] := HKLM64; Roots[3] := HKLM32;
    for I := 0 to 3 do begin
      ResetScenario; Root := Roots[I];
      Message := PreparePreviousInstallations(Restart);
      AssertScenario((Message = '') and (Calls = 1) and not Installed, 'uninstall scope/view ' + IntToStr(I));
    end;

    ResetScenario; Choice := IDNO; DuplicateView := True;
    Message := PreparePreviousInstallations(Restart);
    AssertScenario((Message = '') and (Prompts = 1) and (Calls = 0) and Installed, 'decline, mirrored registry views deduplicated');

    ResetScenario; Choice := IDCANCEL;
    Message := PreparePreviousInstallations(Restart);
    AssertScenario((Message <> '') and (Calls = 0) and Installed, 'cancel');

    ResetScenario; RegisteredCommand := '';
    Message := PreparePreviousInstallations(Restart);
    AssertScenario((Message <> '') and (Calls = 0), 'missing uninstall registration');

    ResetScenario; UninstallerExists := False;
    Message := PreparePreviousInstallations(Restart);
    AssertScenario((Message <> '') and (Calls = 0), 'missing uninstaller file');

    ResetScenario; StartWorks := False; ExitStatus := 5;
    Message := PreparePreviousInstallations(Restart);
    AssertScenario((Message <> '') and Installed, 'failed process launch');

    ResetScenario; ExitStatus := 5;
    Message := PreparePreviousInstallations(Restart);
    AssertScenario((Message <> '') and Installed, 'failed or canceled uninstall');

    ResetScenario; KeepKey := True;
    Message := PreparePreviousInstallations(Restart);
    AssertScenario(Message <> '', 'stale uninstall registration after success');

    ResetScenario; RestartChanged := True; Restart := False;
    Message := PreparePreviousInstallations(Restart);
    AssertScenario((Message <> '') and Restart, 'restart required before copying files');

    ResetScenario; RunningState := 1;
    Message := PreparePreviousInstallations(Restart);
    AssertScenario((Message = '') and (Calls = 1), 'retry after user closes app');

    ResetScenario; RunningState := 1; CloseChoice := IDCANCEL;
    Message := PreparePreviousInstallations(Restart);
    AssertScenario((Message <> '') and (Calls = 0) and (Prompts = 0), 'running app blocks uninstall');

    ResetScenario; RunningState := -1;
    Message := PreparePreviousInstallations(Restart);
    AssertScenario((Message <> '') and (Calls = 0), 'process detection failure blocks uninstall');

    ResetScenario; StartDuringPrompt := True; CloseChoice := IDCANCEL;
    Message := PreparePreviousInstallations(Restart);
    AssertScenario((Message <> '') and (Calls = 0) and (Prompts = 1), 'recheck if app started during uninstall prompt');

    SaveStringToFile(ExpandConstant('{param:ResultFile}'), 'PASS ' + IntToStr(Passed), False);
  except
    SaveStringToFile(ExpandConstant('{param:ResultFile}'), GetExceptionMessage, False);
  end;
end;
