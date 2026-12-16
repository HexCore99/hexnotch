#ifndef AppVersion
  #error Pass /DAppVersion=<Cargo version> to ISCC
#endif

[Setup]
AppId=HexCore99.WiNotch
AppName=WiNotch
AppVersion={#AppVersion}
AppPublisher=HexCore99
AppPublisherURL=https://github.com/HexCore99/wi-notch
AppMutex=Local\HexCore99.WiNotch
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0.19045
DefaultDirName={localappdata}\Programs\WiNotch
DisableDirPage=yes
DisableProgramGroupPage=yes
SetupIconFile=..\assets\icons\wi-notch.ico
UninstallDisplayIcon={app}\wi-notch.exe
UninstallDisplayName=WiNotch
OutputDir=..\target
OutputBaseFilename=WiNotch-Setup-x64
VersionInfoVersion={#AppVersion}.0
WizardStyle=modern

[Files]
Source: "..\target\wi-notch-v{#AppVersion}-windows-x64.exe"; DestDir: "{app}"; DestName: "wi-notch.exe"

[InstallDelete]
; Remove the shortcut created by earlier installers on upgrade.
Type: files; Name: "{userprograms}\Winoch.lnk"; Check: IsUpgrade

[Icons]
Name: "{userprograms}\WiNotch"; Filename: "{app}\wi-notch.exe"

[Run]
Filename: "{app}\wi-notch.exe"; Description: "Launch WiNotch"; Flags: nowait postinstall skipifsilent

[Code]
function IsUpgrade: Boolean;
begin
  Result := RegKeyExists(HKCU, 'Software\Microsoft\Windows\CurrentVersion\Uninstall\HexCore99.WiNotch_is1');
end;

procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
var
  Command: String;
  RunKey: String;
begin
  if CurUninstallStep = usUninstall then begin
    RunKey := 'Software\Microsoft\Windows\CurrentVersion\Run';
    if RegQueryStringValue(HKCU, RunKey, 'wi-notch', Command) then
      if CompareText(Command, ExpandConstant('"{app}\wi-notch.exe"')) = 0 then
        RegDeleteValue(HKCU, RunKey, 'wi-notch');
  end;
end;
