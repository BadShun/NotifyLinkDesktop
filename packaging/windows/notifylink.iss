[Setup]
AppId=io.notifylink.Desktop
AppName=NotifyLink Desktop
AppVersion={#AppVersion}
DefaultDirName={localappdata}\Programs\NotifyLink Desktop
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0.17763
SetupIconFile=notifylink.ico
UninstallDisplayIcon={app}\notifylink.ico
WizardStyle=modern

[Files]
Source: "{#BinDir}\notifylink-desktop.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#VCRuntime}"; DestDir: "{app}"
Source: "notifylink.ico"; DestDir: "{app}"

[Icons]
Name: "{userprograms}\NotifyLink Desktop"; Filename: "{app}\notifylink-desktop.exe"; WorkingDir: "{app}"; IconFilename: "{app}\notifylink.ico"; AppUserModelID: "NotifyLink.Desktop"

[Registry]
Root: HKCU; Subkey: "Software\Classes\AppUserModelId\NotifyLink.Desktop"; ValueType: string; ValueName: "DisplayName"; ValueData: "NotifyLink Desktop"; Flags: uninsdeletekey
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\Run"; ValueName: "NotifyLinkDesktop"; Flags: dontcreatekey uninsdeletevalue
