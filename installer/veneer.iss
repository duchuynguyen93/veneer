#ifndef AppVersion
  #define AppVersion "0.0.0"
#endif

[Setup]
; Fixed forever: Windows uses it to recognise an earlier install (upgrade, uninstall entry).
AppId={{6F3B8E52-4C1A-4D79-9A0E-5B27D8C41F63}
AppName=Veneer
AppVersion={#AppVersion}
AppPublisher=duchuynguyen93
AppPublisherURL=https://github.com/duchuynguyen93/veneer
DefaultDirName={autopf}\Veneer
DefaultGroupName=Veneer
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
UninstallDisplayIcon={app}\veneer.exe
OutputDir=..\dist
OutputBaseFilename=veneer-{#AppVersion}-windows-x64-setup
Compression=lzma2
SolidCompression=yes
WizardStyle=modern

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked

[Files]
Source: "..\target\release\veneer.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\LICENSE"; DestDir: "{app}"; Flags: ignoreversion

; No [UninstallDelete] for %APPDATA%\veneer or %LOCALAPPDATA%\veneer on purpose: the theme
; snapshot there is what "Restore original" needs.

[Icons]
Name: "{autoprograms}\Veneer"; Filename: "{app}\veneer.exe"
Name: "{autodesktop}\Veneer"; Filename: "{app}\veneer.exe"; Tasks: desktopicon

[Run]
Filename: "{app}\veneer.exe"; Description: "{cm:LaunchProgram,Veneer}"; Flags: nowait postinstall skipifsilent
