; The Windows installer (Inno Setup 6): iscc /DVersion=0.2.1 tools\installer.iss
; Expects target\release\codecraft.exe and target\LICENCES.txt, and writes target\CodeCraft-0.2.1-setup.exe.
#ifndef Version
  #error Give the version with /DVersion=
#endif

[Setup]
AppId={{7B0E2C52-6E0B-4B7C-9C1D-2F0A5C0DEC4A}
AppName=CodeCraft
AppVersion={#Version}
AppVerName=CodeCraft {#Version}
AppPublisher=DexWasTaken
VersionInfoVersion={#Version}
; For one user, without admin rights.
PrivilegesRequired=lowest
DefaultDirName={localappdata}\Programs\CodeCraft
DisableDirPage=auto
DisableProgramGroupPage=yes
; Windows 10 version 1809, the first with terminals for other apps, up to Windows 11.
MinVersion=10.0.17763
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
OutputDir=..\target
OutputBaseFilename=CodeCraft-{#Version}-setup
SetupIconFile=..\assets\icon\icon.ico
UninstallDisplayIcon={app}\codecraft.exe
WizardStyle=modern
Compression=lzma2/max
SolidCompression=yes
; CodeCraft closes itself before its updater runs this silently. Whatever is still open gets closed.
CloseApplications=yes
RestartApplications=no

[Tasks]
Name: desktopicon; Description: "Create a desktop shortcut"; Flags: unchecked
Name: languages; Description: "Install error checking for all languages when CodeCraft first starts"; Flags: unchecked

[Files]
Source: "..\target\release\codecraft.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\target\LICENCES.txt"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{userprograms}\CodeCraft"; Filename: "{app}\codecraft.exe"
Name: "{userdesktop}\CodeCraft"; Filename: "{app}\codecraft.exe"; Tasks: desktopicon

[InstallDelete]
; From tools\install.ps1, which this takes over from.
Type: files; Name: "{app}\install.ps1"
Type: files; Name: "{app}\codecraft.old-*.exe"

[UninstallDelete]
Type: files; Name: "{app}\codecraft.old-*.exe"
Type: files; Name: "{app}\install-languages"

[Registry]
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\Uninstall\CodeCraft"; Flags: deletekey dontcreatekey

[Run]
Filename: "{app}\codecraft.exe"; Description: "Start CodeCraft"; Flags: nowait postinstall skipifsilent
; The updater in CodeCraft passes /START=1 to have the new version start once it is installed.
Filename: "{app}\codecraft.exe"; Flags: nowait; Check: StartAgain

[Code]
function StartAgain: Boolean;
begin
  Result := ExpandConstant('{param:start|0}') = '1';
end;

// Tells CodeCraft to press Install all on the Languages page. Not on the updater's silent installs, which
// would otherwise ask for it again with every update, as Setup remembers ticked boxes.
procedure CurStepChanged(CurStep: TSetupStep);
begin
  if (CurStep = ssPostInstall) and WizardIsTaskSelected('languages') and not WizardSilent then
    SaveStringToFile(ExpandConstant('{app}\install-languages'), '', False);
end;
