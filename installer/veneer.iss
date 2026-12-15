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
; The window keeps veneer.exe open: Setup asks the user to close it (the name is the mutex of
; `veneer-win::single_instance`). The tray agent's mutex (`Local\Veneer.Agent`) is NOT listed:
; Setup and Uninstall check AppMutex at start-up, which for Setup is before PrepareToInstall
; could stop the agent (InitializeSetup runs first, then the check, in Setup.MainFunc), so
; listing it would nag on every upgrade. The [Code] below stops the agent by itself instead.
AppMutex=Local\Veneer.App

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
; An upgrade stopped the agent (PrepareToInstall); bring it back when styling was on, which is
; what the Run entry the app writes means. Not a postinstall entry: it runs in silent installs too.
Filename: "{app}\veneer.exe"; Parameters: "agent"; Flags: nowait runasoriginaluser; Check: AgentWasAutostarted

[Code]
const
  RunKey = 'Software\Microsoft\Windows\CurrentVersion\Run';

function AgentWasAutostarted: Boolean;
begin
  Result := RegValueExists(HKEY_CURRENT_USER, RunKey, 'Veneer');
end;

// Runs {app}\veneer.exe with Params and waits; False when it is not installed or did not start.
function RunVeneer(const Params: String): Boolean;
var
  Exe: String;
  Code: Integer;
begin
  Exe := ExpandConstant('{app}\veneer.exe');
  Result := FileExists(Exe) and Exec(Exe, Params, '', SW_HIDE, ewWaitUntilTerminated, Code);
end;

// Upgrade: the agent holds veneer.exe open and has styled windows; it resets them and exits.
function PrepareToInstall(var NeedsRestart: Boolean): String;
begin
  RunVeneer('agent --shutdown');
  Result := '';
end;

// Uninstall. Inno calls this before it checks AppMutex (Setup.Uninstall.pas), so the agent is
// gone by then. A silent uninstall never restores the theme: that is the caller's decision.
function InitializeUninstall: Boolean;
begin
  RunVeneer('agent --shutdown');
  if not UninstallSilent then
  begin
    if MsgBox('Restore the original look before uninstalling?', mbConfirmation, MB_YESNO) = IDYES then
      RunVeneer('restore');
  end;
  Result := True;
end;

// Forget the auto-start entry the app wrote at run time (it is not an [Registry] entry of ours,
// so the installer cannot remove it by itself).
procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
begin
  if CurUninstallStep = usUninstall then
    RegDeleteValue(HKEY_CURRENT_USER, RunKey, 'Veneer');
end;
