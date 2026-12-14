#ifndef UpgradeTest
function ApplicationRunningState: Integer;
var
  Locator, Services, Processes: Variant;
begin
  Result := -1;
  try
    Locator := CreateOleObject('WbemScripting.SWbemLocator');
    Services := Locator.ConnectServer('', 'root\CIMV2');
    Processes := Services.ExecQuery(
      'SELECT ProcessId FROM Win32_Process WHERE Name = ''jxl-batch-convert.exe'' OR Name = ''creepios-jxl-batch-convert.exe''');
    if Processes.Count > 0 then Result := 1 else Result := 0;
  except
    Log('Could not check application processes: ' + GetExceptionMessage);
  end;
end;

function AskCloseRunningApplication: Integer;
begin
  Result := SuppressibleMsgBox(
    'JXL Batch Convert is running. Finish or cancel any conversions, then close the application before continuing.' + #13#10#13#10 +
    'Click Retry after closing it, or Cancel to stop Setup. Setup will not force-close the application.',
    mbInformation, MB_RETRYCANCEL, IDCANCEL);
end;
#endif

function EnsureApplicationClosed: String;
var
  State: Integer;
begin
  Result := '';
  while True do begin
    State := ApplicationRunningState;
    if State = 0 then Exit;
    if State < 0 then begin
      Result := 'Setup could not verify whether JXL Batch Convert is running. Check that Windows Management Instrumentation is available, close the application, and run Setup again.';
      Exit;
    end;
    if AskCloseRunningApplication <> IDRETRY then begin
      Result := 'Setup stopped because JXL Batch Convert is running. Close it before running Setup again.';
      Exit;
    end;
  end;
end;
