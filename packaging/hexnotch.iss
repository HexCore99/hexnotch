#ifndef AppVersion
  #error Pass /DAppVersion=<Cargo version> to ISCC
#endif

[Setup]
AppId=HexCore99.WiNotch
AppName=HexNotch
AppVersion={#AppVersion}
AppPublisher=HexCore99
AppPublisherURL=https://github.com/HexCore99/hexnotch
AppMutex=Local\HexCore99.WiNotch
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0.19045
DefaultDirName={localappdata}\Programs\HexNotch
UsePreviousAppDir=yes
RestartApplications=no
DisableDirPage=yes
DisableProgramGroupPage=yes
SetupIconFile=..\assets\icons\hexnotch.ico
UninstallDisplayIcon={app}\HexNotch.exe
UninstallDisplayName=HexNotch
OutputDir=..\target
OutputBaseFilename=HexNotch-Setup-x64
VersionInfoVersion={#AppVersion}.0
WizardStyle=modern

[Files]
Source: "..\target\hexnotch-v{#AppVersion}-windows-x64.exe"; DestDir: "{app}"; DestName: "HexNotch.exe"

[Icons]
Name: "{userprograms}\HexNotch"; Filename: "{app}\HexNotch.exe"

[Registry]
Root: HKCU; Subkey: "Software\Classes\hexnotch-snip"; Flags: uninsdeletekey

[Run]
Filename: "{app}\HexNotch.exe"; Description: "Launch HexNotch"; Flags: nowait postinstall skipifsilent

[Code]
const
  RunKey = 'Software\Microsoft\Windows\CurrentVersion\Run';
  RunValue = 'wi-notch';
  UninstallKey = 'Software\Microsoft\Windows\CurrentVersion\Uninstall\HexCore99.WiNotch_is1';

var
  UpgradingInPlace: Boolean;

function AppCommand(const ExeName: String): String;
begin
  Result := '"' + AddBackslash(ExpandConstant('{app}')) + ExeName + '"';
end;

function PrepareToInstall(var NeedsRestart: Boolean): String;
var
  PreviousDir: String;
begin
  Result := '';
  UpgradingInPlace := RegQueryStringValue(HKCU, UninstallKey, 'InstallLocation', PreviousDir);
  if UpgradingInPlace and
     (CompareText(AddBackslash(PreviousDir), AddBackslash(ExpandConstant('{app}'))) <> 0) then
    Result := 'Install HexNotch over the existing installation at ' + PreviousDir + '.';
end;

procedure CurStepChanged(CurStep: TSetupStep);
var
  Command: String;
begin
  if (CurStep = ssPostInstall) and UpgradingInPlace then begin
    { Keep the value name so that Windows retains its Startup Apps approval. }
    if RegQueryStringValue(HKCU, RunKey, RunValue, Command) and
       (CompareText(Command, AppCommand('wi-notch.exe')) = 0) then
      if not RegWriteStringValue(HKCU, RunKey, RunValue, AppCommand('HexNotch.exe')) then begin
        Log('Could not update startup. Keeping the previous executable so the startup entry still works.');
        exit;
      end;

    { The new executable and Start shortcut are already installed at this point. }
    if FileExists(ExpandConstant('{app}\wi-notch.exe')) then
      if not DeleteFile(ExpandConstant('{app}\wi-notch.exe')) then
        Log('Could not remove the previous executable. Close any remaining WiNotch processes and run Setup again.');
    DeleteFile(ExpandConstant('{userprograms}\WiNotch.lnk'));
    DeleteFile(ExpandConstant('{userprograms}\Winoch.lnk'));
  end;
end;

procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
var
  Command: String;
begin
  if (CurUninstallStep = usUninstall) and RegQueryStringValue(HKCU, RunKey, RunValue, Command) then
    if (CompareText(Command, AppCommand('HexNotch.exe')) = 0) or
       (CompareText(Command, AppCommand('wi-notch.exe')) = 0) then
      RegDeleteValue(HKCU, RunKey, RunValue);
end;
