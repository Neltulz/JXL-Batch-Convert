// Registry access and process execution are separated so the decision flow can
// be exercised by a headless harness without uninstalling a real application.
var
  HandledPreviousUninstallers: TArrayOfString;

#ifndef UpgradeTest
function PreviousInstallValue(Root: Integer; const Key, Name: String; var Value: String): Boolean;
begin
  Result := RegQueryStringValue(Root, Key, Name, Value);
end;

function PreviousInstallExists(Root: Integer; const Key: String): Boolean;
begin
  Result := RegKeyExists(Root, Key);
end;

function PreviousUninstallerExists(const Filename: String): Boolean;
begin
  Result := FileExists(Filename);
end;

function AskRemovePrevious(const Version: String): Integer;
begin
  Result := SuppressibleMsgBox(
    'JXL Batch Convert ' + Version + ' is already installed.' + #13#10#13#10 +
    'Uninstall it before installing version {#AppVersion}?' + #13#10#13#10 +
    'Yes: uninstall the existing application, then install the new version.' + #13#10 +
    'No: continue without uninstalling (upgrade in place).' + #13#10 +
    'Cancel: stop this installation.' + #13#10#13#10 +
    'Settings are kept unless you selected the optional reset on the previous page.',
    mbConfirmation, MB_YESNOCANCEL, IDNO);
end;

function RunPreviousUninstaller(const Filename: String; var ExitCode: Integer): Boolean;
begin
  Result := Exec(Filename, '/VERYSILENT /SUPPRESSMSGBOXES /NORESTART',
    ExtractFileDir(Filename), SW_HIDE, ewWaitUntilTerminated, ExitCode);
  if (not Result) and (ExitCode = 740) then
    Result := ShellExec('runas', Filename, '/VERYSILENT /SUPPRESSMSGBOXES /NORESTART',
      ExtractFileDir(Filename), SW_SHOWNORMAL, ewWaitUntilTerminated, ExitCode);
end;

function PreviousPendingOperations: String;
begin
  Result := MakePendingFileRenameOperationsChecksum;
end;
#endif

const
  PreviousInstallKey = 'Software\Microsoft\Windows\CurrentVersion\Uninstall\com.neltulz.jxlbatchconvert.inno_is1';

function PreparePreviousInstallation(Root: Integer; var NeedsRestart: Boolean): String;
var
  Command, Filename, Version, BeforeUninstall: String;
  Choice, ExitCode, I: Integer;
begin
  Result := '';
  if not PreviousInstallExists(Root, PreviousInstallKey) then Exit;
  Command := '';
  PreviousInstallValue(Root, PreviousInstallKey, 'UninstallString', Command);
  // Registry views can expose the same installation. Ask only once per path.
  for I := 0 to GetArrayLength(HandledPreviousUninstallers) - 1 do
    if CompareText(HandledPreviousUninstallers[I], Command) = 0 then Exit;
  I := GetArrayLength(HandledPreviousUninstallers);
  SetArrayLength(HandledPreviousUninstallers, I + 1);
  HandledPreviousUninstallers[I] := Command;
  Version := '';
  PreviousInstallValue(Root, PreviousInstallKey, 'DisplayVersion', Version);
  if Version = '' then Version := '(unknown version)';
  Choice := AskRemovePrevious(Version);
  if Choice = IDNO then Exit;
  if Choice <> IDYES then begin
    Result := 'Installation canceled. The existing application was not uninstalled.';
    Exit;
  end;

  if Trim(Command) = '' then begin
    Result := 'The previous installation has no registered uninstaller. Remove it from Windows Installed apps, then run Setup again.';
    Exit;
  end;
  // Inno registers a quoted executable path without arguments. Do not execute
  // a shell command or forward arbitrary registry-supplied arguments.
  Filename := RemoveQuotes(Trim(Command));
  if not PreviousUninstallerExists(Filename) then begin
    Result := 'The previous uninstaller could not be found. Repair or remove the old installation, then run Setup again.';
    Exit;
  end;
  BeforeUninstall := PreviousPendingOperations;
  Result := EnsureApplicationClosed;
  if Result <> '' then Exit;
  if not RunPreviousUninstaller(Filename, ExitCode) then begin
    Result := 'Could not start the previous uninstaller. Windows error: ' + IntToStr(ExitCode) + '.';
    Exit;
  end;
  if ExitCode <> 0 then begin
    Result := 'The previous uninstall did not finish (exit code ' + IntToStr(ExitCode) + '). Setup has not copied any new files. Close the application and try again.';
    Exit;
  end;
  if BeforeUninstall <> PreviousPendingOperations then begin
    NeedsRestart := True;
    Result := 'Restart Windows to finish removing the previous version, then run this installer again.';
    Exit;
  end;
  if PreviousInstallExists(Root, PreviousInstallKey) then
    Result := 'The previous installation is still registered. Remove it from Windows Installed apps, then run Setup again.';
end;

function PreparePreviousInstallations(var NeedsRestart: Boolean): String;
begin
  // Check this product only, in both registry views and installation scopes.
  // Silent installs default to No: they never uninstall without a user choice.
  SetArrayLength(HandledPreviousUninstallers, 0);
  Result := EnsureApplicationClosed;
  if Result <> '' then Exit;
  Result := PreparePreviousInstallation(HKCU64, NeedsRestart);
  if Result <> '' then Exit;
  Result := PreparePreviousInstallation(HKCU32, NeedsRestart);
  if Result <> '' then Exit;
  Result := PreparePreviousInstallation(HKLM64, NeedsRestart);
  if Result <> '' then Exit;
  Result := PreparePreviousInstallation(HKLM32, NeedsRestart);
  if Result <> '' then Exit;
  Result := EnsureApplicationClosed;
end;

