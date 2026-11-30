; Version and packaged source path are supplied by scripts/build-inno.mjs.
#ifndef AppVersion
  #error AppVersion must be supplied by the build script
#endif
#ifndef PackageDir
  #error PackageDir must be supplied by the build script
#endif

[Setup]
AppId=com.neltulz.jxlbatchconvert.inno
AppName=JXL Batch Convert
AppVersion={#AppVersion}
AppPublisher=Neil V. Moore
AppPublisherURL=https://github.com/Neltulz/JXL-Batch-Convert
AppSupportURL=https://github.com/Neltulz/JXL-Batch-Convert/issues
AppUpdatesURL=https://github.com/Neltulz/JXL-Batch-Convert/releases
DefaultDirName={localappdata}\Programs\JXL Batch Convert
DefaultGroupName=JXL Batch Convert
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0.17763
LicenseFile=..\..\LICENSE
SetupIconFile=..\icon.ico
UninstallDisplayIcon={app}\jxl-batch-convert.exe
OutputDir=..\release
OutputBaseFilename=JXL-Batch-Convert-{#AppVersion}-windows-x64-setup
Compression=lzma2
SolidCompression=yes
WizardStyle=modern
CloseApplications=no
RestartApplications=no
UninstallDisplayName=JXL Batch Convert

[Tasks]
Name: desktopicon; Description: "Create a desktop shortcut"; GroupDescription: "Shortcuts:"; Flags: unchecked

[Files]
Source: "{#PackageDir}\*"; DestDir: "{app}"; Flags: ignoreversion recursesubdirs createallsubdirs
Source: "..\..\LICENSE"; DestDir: "{app}"; DestName: "LICENSE-GPL-3.0.txt"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\JXL Batch Convert"; Filename: "{app}\jxl-batch-convert.exe"; WorkingDir: "{app}"; AppUserModelID: "com.neltulz.jxlbatchconvert"
Name: "{autodesktop}\JXL Batch Convert"; Filename: "{app}\jxl-batch-convert.exe"; WorkingDir: "{app}"; Tasks: desktopicon

[Run]
Filename: "{app}\jxl-batch-convert.exe"; Description: "Launch JXL Batch Convert"; Flags: nowait postinstall skipifsilent unchecked
