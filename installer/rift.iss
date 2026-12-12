; Rift installer. Build: iscc /DAppVersion=x.y.z /DExePath=<rift.exe> /DOutDir=<dir> installer\rift.iss
; Normally driven by scripts\release.ps1.
#ifndef AppVersion
  #error Pass /DAppVersion=x.y.z
#endif
#ifndef ExePath
  #error Pass /DExePath=path\to\rift.exe
#endif
#ifndef OutDir
  #define OutDir "."
#endif

[Setup]
AppId={{6D1F2B7E-5C0A-4E57-9B6B-7A1E2C3D4F10}
AppName=Rift
AppVersion={#AppVersion}
AppPublisher=Jonas Leiner
DefaultDirName={autopf}\Rift
; Per-user by default (%LOCALAPPDATA%\Programs\Rift); the dialog offers all-users.
PrivilegesRequired=lowest
PrivilegesRequiredOverridesAllowed=dialog
DisableDirPage=no
DisableProgramGroupPage=yes
DefaultGroupName=Rift
UninstallDisplayIcon={app}\rift.exe
OutputDir={#OutDir}
OutputBaseFilename=Rift-Setup-{#AppVersion}
SetupIconFile=..\assets\rift.ico
LicenseFile=..\LICENSE
Compression=lzma2/max
SolidCompression=yes
WizardStyle=modern
ArchitecturesInstallIn64BitMode=x64compatible
ArchitecturesAllowed=x64compatible
CloseApplications=yes
RestartApplications=no

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"
Name: "german"; MessagesFile: "compiler:Languages\German.isl"

[CustomMessages]
english.RemoveSettings=Also remove Rift settings and saved connections (%1)?
german.RemoveSettings=Auch Rift-Einstellungen und gespeicherte Verbindungen entfernen (%1)?

[Files]
Source: "{#ExePath}"; DestDir: "{app}"; DestName: "rift.exe"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\Rift"; Filename: "{app}\rift.exe"

[Run]
Filename: "{app}\rift.exe"; Description: "{cm:LaunchProgram,Rift}"; Flags: nowait postinstall skipifsilent

[Code]
function ConfigDir(): String;
begin
  // Same lookup as the app: HKCU\Software\Rift\ConfigDir, else %APPDATA%\Rift.
  if not RegQueryStringValue(HKCU, 'Software\Rift', 'ConfigDir', Result) or (Result = '') then
    Result := ExpandConstant('{userappdata}\Rift');
end;

procedure RemoveRiftData(Dir: String);
var
  FindRec: TFindRec;
begin
  // Only Rift's own files: the user may have pointed ConfigDir at a shared folder.
  DelTree(Dir + '\profiles', True, True, True);
  DeleteFile(Dir + '\config.toml');
  if FindFirst(Dir + '\config.toml.bad-*', FindRec) then
  try
    repeat
      if (FindRec.Attributes and FILE_ATTRIBUTE_DIRECTORY) = 0 then
        DeleteFile(Dir + '\' + FindRec.Name);
    until not FindNext(FindRec);
  finally
    FindClose(FindRec);
  end;
  RemoveDir(Dir); // only succeeds when empty
end;

procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
var
  Dir: String;
begin
  // Settings stay unless the user ticks yes; silent uninstalls (updates) keep them.
  if (CurUninstallStep = usPostUninstall) and not UninstallSilent() then
  begin
    Dir := ConfigDir();
    if DirExists(Dir) and
       (MsgBox(FmtMessage(CustomMessage('RemoveSettings'), [Dir]), mbConfirmation, MB_YESNO or MB_DEFBUTTON2) = IDYES) then
    begin
      RemoveRiftData(Dir);
      RegDeleteKeyIncludingSubkeys(HKCU, 'Software\Rift');
    end;
  end;
end;
