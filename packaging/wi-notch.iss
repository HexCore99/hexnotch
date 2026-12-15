#ifndef AppVersion
  #error Pass /DAppVersion=<Cargo version> to ISCC
#endif

[Setup]
AppId=HexCore99.WiNotch
AppName=Winoch
AppVersion={#AppVersion}
AppPublisher=HexCore99
AppPublisherURL=https://github.com/HexCore99/wi-notch
AppMutex=Local\HexCore99.WiNotch
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0.22000
DefaultDirName={localappdata}\Programs\Winoch
DisableDirPage=yes
DisableProgramGroupPage=yes
SetupIconFile=..\assets\icons\wi-notch.ico
UninstallDisplayIcon={app}\wi-notch.exe
UninstallDisplayName=Winoch
OutputDir=..\target
OutputBaseFilename=Winoch-Setup-x64
VersionInfoVersion={#AppVersion}.0
WizardStyle=modern

[Files]
Source: "..\target\wi-notch-v{#AppVersion}-windows-x64.exe"; DestDir: "{app}"; DestName: "wi-notch.exe"

[Icons]
Name: "{userprograms}\Winoch"; Filename: "{app}\wi-notch.exe"

[Run]
Filename: "{app}\wi-notch.exe"; Description: "Launch Winoch"; Flags: nowait postinstall skipifsilent

[Code]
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
