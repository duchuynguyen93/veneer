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
; Registers the .veneer extension below; Explorer must be told.
ChangesAssociations=yes
; The window and the tray agent keep veneer.exe open: Setup asks the user to close them (the
; names are the mutexes of `veneer-win::single_instance` and `veneer-win::agent`).
AppMutex=Local\Veneer.Agent,Local\Veneer.App

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked

[Files]
Source: "..\target\release\veneer.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\LICENSE"; DestDir: "{app}"; Flags: ignoreversion

; No [UninstallDelete] for %APPDATA%\veneer or %LOCALAPPDATA%\veneer on purpose: the theme
; snapshot there is what "Restore original" needs.

; Double-clicking a theme pack runs `veneer.exe "<file>"`, which asks whether to import it.
; HKA is HKCU here (PrivilegesRequired=lowest), so nothing needs admin and uninstall removes it.
[Registry]
Root: HKA; Subkey: "Software\Classes\.veneer"; ValueType: string; ValueName: ""; ValueData: "Veneer.ThemePack"; Flags: uninsdeletevalue uninsdeletekeyifempty
Root: HKA; Subkey: "Software\Classes\Veneer.ThemePack"; ValueType: string; ValueName: ""; ValueData: "Veneer theme"; Flags: uninsdeletekey
Root: HKA; Subkey: "Software\Classes\Veneer.ThemePack\DefaultIcon"; ValueType: string; ValueName: ""; ValueData: "{app}\veneer.exe,0"
Root: HKA; Subkey: "Software\Classes\Veneer.ThemePack\shell\open\command"; ValueType: string; ValueName: ""; ValueData: """{app}\veneer.exe"" ""%1"""

[Icons]
Name: "{autoprograms}\Veneer"; Filename: "{app}\veneer.exe"
Name: "{autodesktop}\Veneer"; Filename: "{app}\veneer.exe"; Tasks: desktopicon

[Run]
Filename: "{app}\veneer.exe"; Description: "{cm:LaunchProgram,Veneer}"; Flags: nowait postinstall skipifsilent

; Uninstall: put every restyled window back (the agent resets them and exits), then forget the
; auto-start entry the app wrote at run time (it is not an [Registry] entry of ours, so the
; installer cannot remove it by itself).
[UninstallRun]
Filename: "{app}\veneer.exe"; Parameters: "agent --shutdown"; Flags: runhidden; RunOnceId: "StopVeneerAgent"

[Code]
procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
begin
  if CurUninstallStep = usUninstall then
    RegDeleteValue(HKEY_CURRENT_USER, 'Software\Microsoft\Windows\CurrentVersion\Run', 'Veneer');
end;
