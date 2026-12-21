#ifndef AppVersion
  #error AppVersion is required
#endif

[Setup]
AppId={{E88A1FA4-46CA-4ABD-9E63-B44E8B8F3CA1}
AppName=DiskForge
AppVersion={#AppVersion}
AppPublisher=Jack Mole
AppPublisherURL=https://github.com/Jmole2667/DiskManager2.0
AppUpdatesURL=https://github.com/Jmole2667/DiskManager2.0/releases
DefaultDirName={localappdata}\MoleDisk
DefaultGroupName=DiskForge
DisableDirPage=yes
DisableProgramGroupPage=yes
UsePreviousAppDir=no
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
OutputDir=..\dist
OutputBaseFilename=DiskForge-Setup
Compression=lzma2
SolidCompression=yes
WizardStyle=modern
CloseApplications=yes
RestartApplications=no
UninstallDisplayIcon={app}\moledisk.exe

[Files]
Source: "..\target\release\moledisk.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\target\release\md-bench.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\target\release\df-admin.exe"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{group}\DiskForge"; Filename: "{app}\moledisk.exe"
Name: "{group}\Uninstall DiskForge"; Filename: "{uninstallexe}"
Name: "{autodesktop}\DiskForge"; Filename: "{app}\moledisk.exe"; Tasks: desktopicon

[InstallDelete]
Type: files; Name: "{userprograms}\MoleDisk\MoleDisk.lnk"
Type: files; Name: "{userprograms}\MoleDisk\Uninstall MoleDisk.lnk"
Type: files; Name: "{userdesktop}\MoleDisk.lnk"

[Tasks]
Name: "desktopicon"; Description: "Create a desktop shortcut"; Flags: unchecked
Name: "explorermenu"; Description: "Add Analyse with DiskForge to Explorer folder and drive menus"; Flags: unchecked

[Registry]
Root: HKCU; Subkey: "Software\Classes\Directory\shell\DiskForge.Analyse"; ValueType: string; ValueName: ""; ValueData: "Analyse with DiskForge"; Flags: uninsdeletekey; Tasks: explorermenu
Root: HKCU; Subkey: "Software\Classes\Directory\shell\DiskForge.Analyse\command"; ValueType: string; ValueName: ""; ValueData: """{app}\moledisk.exe"" --scan ""%1"""; Tasks: explorermenu
Root: HKCU; Subkey: "Software\Classes\Drive\shell\DiskForge.Analyse"; ValueType: string; ValueName: ""; ValueData: "Analyse with DiskForge"; Flags: uninsdeletekey; Tasks: explorermenu
Root: HKCU; Subkey: "Software\Classes\Drive\shell\DiskForge.Analyse\command"; ValueType: string; ValueName: ""; ValueData: """{app}\moledisk.exe"" --scan ""%1."""; Tasks: explorermenu

[Run]
Filename: "{app}\moledisk.exe"; Description: "Launch DiskForge"; Flags: nowait postinstall skipifsilent
Filename: "{app}\moledisk.exe"; Flags: nowait skipifnotsilent; Check: IsAutoUpdate

[Code]
function IsAutoUpdate(): Boolean;
begin
  Result := ExpandConstant('{param:MOLEDISKUPDATE|0}') = '1';
end;
