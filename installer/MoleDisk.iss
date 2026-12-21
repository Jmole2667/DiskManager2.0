#ifndef AppVersion
  #error AppVersion is required
#endif

[Setup]
AppId={{E88A1FA4-46CA-4ABD-9E63-B44E8B8F3CA1}
AppName=MoleDisk
AppVersion={#AppVersion}
AppPublisher=Jack Mole
AppPublisherURL=https://github.com/Jmole2667/DiskManager2.0
AppUpdatesURL=https://github.com/Jmole2667/DiskManager2.0/releases
DefaultDirName={localappdata}\MoleDisk
DefaultGroupName=MoleDisk
DisableDirPage=yes
DisableProgramGroupPage=yes
UsePreviousAppDir=no
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
OutputDir=..\dist
OutputBaseFilename=MoleDisk-Setup
Compression=lzma2
SolidCompression=yes
WizardStyle=modern
CloseApplications=yes
RestartApplications=no
UninstallDisplayIcon={app}\moledisk.exe

[Files]
Source: "..\target\release\moledisk.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\target\release\md-bench.exe"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{group}\MoleDisk"; Filename: "{app}\moledisk.exe"
Name: "{group}\Uninstall MoleDisk"; Filename: "{uninstallexe}"
Name: "{autodesktop}\MoleDisk"; Filename: "{app}\moledisk.exe"; Tasks: desktopicon

[Tasks]
Name: "desktopicon"; Description: "Create a desktop shortcut"; Flags: unchecked

[Run]
Filename: "{app}\moledisk.exe"; Description: "Launch MoleDisk"; Flags: nowait postinstall skipifsilent
Filename: "{app}\moledisk.exe"; Flags: nowait skipifnotsilent; Check: IsAutoUpdate

[Code]
function IsAutoUpdate(): Boolean;
begin
  Result := ExpandConstant('{param:MOLEDISKUPDATE|0}') = '1';
end;
