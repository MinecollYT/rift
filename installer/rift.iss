; Rift installer. Build: iscc /DAppVersion=x.y.z /DExePath=<rift.exe> /DOutDir=<dir> installer\rift.iss
; Normally driven by scripts\release.ps1.
#ifndef AppVersion
  #error Pass /DAppVersion=x.y.z
#endif
#ifndef ExePath
  #error Pass /DExePath=path\to\rift.exe
#endif
#ifndef NoticesPath
  #error Pass /DNoticesPath=path\to\THIRD_PARTY_LICENSES.txt (scripts\third-party-notices.ps1)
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
Name: "spanish"; MessagesFile: "compiler:Languages\Spanish.isl"
Name: "french"; MessagesFile: "compiler:Languages\French.isl"
Name: "brazilianportuguese"; MessagesFile: "compiler:Languages\BrazilianPortuguese.isl"
Name: "russian"; MessagesFile: "compiler:Languages\Russian.isl"
Name: "japanese"; MessagesFile: "compiler:Languages\Japanese.isl"
Name: "korean"; MessagesFile: "compiler:Languages\Korean.isl"
; Rift also speaks Simplified and Traditional Chinese, but Inno Setup ships no
; Chinese messages, so Setup is in English there.

[CustomMessages]
english.RemoveSettings=Also remove Rift settings, saved connections, passwords and keys (%1)?
german.RemoveSettings=Auch Rift-Einstellungen, gespeicherte Verbindungen, Passwörter und Schlüssel entfernen (%1)?
spanish.RemoveSettings=¿Eliminar también los ajustes, las conexiones guardadas, las contraseñas y las claves de Rift (%1)?
french.RemoveSettings=Supprimer aussi les paramètres, les connexions enregistrées, les mots de passe et les clés de Rift (%1) ?
brazilianportuguese.RemoveSettings=Remover também as configurações, as conexões salvas, as senhas e as chaves do Rift (%1)?
russian.RemoveSettings=Удалить также настройки Rift, сохранённые подключения, пароли и ключи (%1)?
japanese.RemoveSettings=Rift の設定、保存した接続、パスワード、キーも削除しますか (%1)?
korean.RemoveSettings=Rift 설정, 저장된 연결, 암호, 키도 제거하시겠습니까(%1)?

[Files]
Source: "{#ExePath}"; DestDir: "{app}"; DestName: "rift.exe"; Flags: ignoreversion
; Licenses: Rift's own, the overview, and the texts of every linked crate.
Source: "..\LICENSE"; DestDir: "{app}"; DestName: "LICENSE.txt"; Flags: ignoreversion
Source: "..\THIRD_PARTY.md"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#NoticesPath}"; DestDir: "{app}"; DestName: "THIRD_PARTY_LICENSES.txt"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\Rift"; Filename: "{app}\rift.exe"

[Run]
Filename: "{app}\rift.exe"; Description: "{cm:LaunchProgram,Rift}"; Flags: nowait postinstall skipifsilent; Check: not RelaunchRequested
; In-app update (rift.exe passes /RELAUNCH=1): start Rift again even when silent,
; as the user who started Setup, never elevated.
Filename: "{app}\rift.exe"; Flags: nowait runasoriginaluser; Check: RelaunchRequested

[Code]
function RelaunchRequested(): Boolean;
begin
  // Only the exact value 1 counts; the value itself is never passed on.
  Result := ExpandConstant('{param:RELAUNCH|0}') = '1';
end;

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
  // Private keys too large for Credential Manager (DPAPI-encrypted, see secrets.rs).
  DelTree(Dir + '\keys', True, True, True);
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
  ResultCode: Integer;
begin
  // Settings stay unless the user ticks yes; silent uninstalls (updates) keep them.
  // Asked before the files go: rift.exe removes its Credential Manager entries.
  if (CurUninstallStep = usUninstall) and not UninstallSilent() then
  begin
    Dir := ConfigDir();
    if DirExists(Dir) and
       (MsgBox(FmtMessage(CustomMessage('RemoveSettings'), [Dir]), mbConfirmation, MB_YESNO or MB_DEFBUTTON2) = IDYES) then
    begin
      // Saved passwords, passphrases and keys (targets Rift/<kind>/<uuid>).
      if not Exec(ExpandConstant('{app}\rift.exe'), '--purge-secrets', '', SW_HIDE, ewWaitUntilTerminated, ResultCode) or (ResultCode <> 0) then
        Log('rift.exe --purge-secrets failed: ' + IntToStr(ResultCode));
      RemoveRiftData(Dir);
      RegDeleteKeyIncludingSubkeys(HKCU, 'Software\Rift');
    end;
  end;
end;
