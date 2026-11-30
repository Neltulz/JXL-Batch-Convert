; -- Creepios JXL Batch Convert Installer Script --

[Setup]
AppName=Creepios JXL Batch Convert
AppVersion=0.0.7
; Use {localappdata} so the app can write to its config file without Admin errors
DefaultDirName={localappdata}\CreepiosJXL
DefaultGroupName=CreepiosJXL
UninstallDisplayIcon={app}\creepios-jxl-batch-convert.exe
Compression=lzma2
SolidCompression=yes
OutputDir=.
OutputBaseFilename=creepios-jxl-batch-convert-v0-0-7-fixed-installer-v2

[Files]
; Main EXE
Source: "build\creepios-jxl-batch-convert.exe"; DestDir: "{app}"; Flags: ignoreversion

; Bin folder and contents
Source: "build\bin\*"; DestDir: "{app}\bin"; Flags: ignoreversion recursesubdirs createallsubdirs

; Icons folder - put inside package.nw so relative paths work
Source: "build\icons\*"; DestDir: "{app}\package.nw\icons"; Flags: ignoreversion recursesubdirs createallsubdirs

; Locales and other NW.js files
Source: "build\*"; DestDir: "{app}"; Flags: ignoreversion recursesubdirs createallsubdirs; Excludes: "creepios-jxl-batch-convert.exe,bin,icons"

[Icons]
; Shortcuts for Start Menu and Desktop
Name: "{group}\Creepios JXL Batch Convert"; Filename: "{app}\creepios-jxl-batch-convert.exe"; WorkingDir: "{app}"
Name: "{commondesktop}\Creepios JXL Batch Convert"; Filename: "{app}\creepios-jxl-batch-convert.exe"; WorkingDir: "{app}"

[Run]
; Option to launch the app immediately after installation
Filename: "{app}\creepios-jxl-batch-convert.exe"; Description: "Launch Creepios JXL Batch Convert"; Flags: nowait postinstall skipifsilent
