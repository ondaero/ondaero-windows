; SPDX-License-Identifier: GPL-3.0-or-later
; Copyright (C) 2026 zickrian
;
; Ondaero for Windows' setup (Inno Setup 6.6 or newer): for you alone, no administrator, in your own programs
; folder; a Start menu entry, Ondaero in Settings → Apps → Installed apps, and Ondaero in your sign-in's Run list if you
; want it. In a signed release, beside ondaero.exe goes Ondaero's identity package (Ondaero-identity.msix, signed with it, and
; the pictures its manifest names), which Ondaero registers as it starts so Windows lets it read notifications and
; calendars; the uninstaller takes it away (docs/platforms.md).
;
; Over an older Ondaero it updates in place: your settings stay where they are (%APPDATA%\Ondaero), a running Ondaero is
; closed as its own Quit closes it (wherever it runs from) and started again once the new one is in place. Ondaero's
; own Update runs it quietly (/VERYSILENT); `winget` does too.
;
; Built by the release workflow:
;   iscc /DVersion=<version> /DSource=<folder with ondaero.exe> ondaero.iss
; with /DIdentity=<Ondaero-identity.msix> when the release is signed (Windows registers no unsigned one);
; signed with /DSign and a sign tool named "ondaero" (/Sondaero=<command> $f): the uninstaller and the setup both.

#ifndef Version
  #error Pass the version: iscc /DVersion=1.8.0 ...
#endif
#ifndef Source
  #define Source "..\..\target\x86_64-pc-windows-msvc\release"
#endif
; Windows' version fields take four numbers: a test version's 1.9.0-beta.1 is 1.9.0.0.
#if Pos("-", Version) > 0
  #define Numbers Copy(Version, 1, Pos("-", Version) - 1) + ".0"
#else
  #define Numbers Version + ".0"
#endif
; Ondaero's id in Windows' list of installed apps: never changes, so each setup finds the one before it.
#define Id "0C05CE6B-DA32-4461-8147-B4B9C753CCE9"

[Setup]
AppId={{{#Id}}
AppName=Ondaero
AppVersion={#Version}
AppVerName=Ondaero {#Version}
AppPublisher=Ondaero
AppPublisherURL=https://github.com/ondaero/ondaero-windows
AppSupportURL=https://github.com/ondaero/ondaero-windows/issues
AppUpdatesURL=https://github.com/ondaero/ondaero-windows/releases
AppContact=https://github.com/ondaero/ondaero-windows/issues
AppComments=The island at the top of the screen
AppCopyright=Copyright (C) 2026 zickrian and Ondaero contributors
DefaultDirName={localappdata}\Programs\Ondaero
DisableDirPage=yes
DisableProgramGroupPage=yes
; Nothing to choose before installing but whether Ondaero starts with Windows: that page's Next installs.
DisableReadyPage=yes
PrivilegesRequired=lowest
; x64 only (Ondaero isn't built for Arm yet; Windows on Arm runs it as x64).
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
; Windows 10 from version 2004 (build 19041) and Windows 11; on older Windows, Setup says so ([Messages]) and stops.
MinVersion=10.0.19041
; One setup at a time.
SetupMutex=OndaeroSetup.app
; Ondaero is closed in PrepareToInstall below, not with AppMutex: its message can't be answered in a quiet update and
; comes before Setup could close Ondaero itself. What still holds a file then (an AI's hook waiting on Ondaero)
; is closed by Windows' Restart Manager, ended if it doesn't close. Ondaero is started again by [Run].
CloseApplications=force
RestartApplications=no
OutputDir=.
OutputBaseFilename=ondaero-{#Version}-windows-x64-setup
Compression=lzma2/ultra64
LZMAUseSeparateProcess=yes
LZMADictionarySize=65536
SolidCompression=yes
; Windows 11's look, light or dark as Windows is.
WizardStyle=modern dynamic
; Ondaero's logo at each scale Windows draws the wizard at (icons.py draws them).
WizardSmallImageFile=wizard\small-58.png,wizard\small-77.png,wizard\small-97.png,wizard\small-116.png,wizard\small-124.png,wizard\small-143.png,wizard\small-159.png
WizardImageFile=wizard\large-202.png,wizard\large-269.png,wizard\large-336.png,wizard\large-403.png,wizard\large-430.png,wizard\large-498.png,wizard\large-534.png
SetupIconFile=ondaero.ico
; Settings → Apps → Installed apps: Ondaero, its icon, Ondaero, the version; its size Setup works out itself.
UninstallDisplayName=Ondaero
UninstallDisplayIcon={app}\ondaero.exe
; The GPL asks no one to accept it to use Ondaero: shown, with no "I accept" to click.
InfoBeforeFile=..\..\LICENSE
; The setup's own Properties → Details.
VersionInfoVersion={#Numbers}
VersionInfoProductVersion={#Numbers}
VersionInfoTextVersion={#Version}
VersionInfoProductTextVersion={#Version}
VersionInfoCompany=Ondaero
VersionInfoCopyright=Copyright (C) 2026 zickrian and Ondaero contributors
VersionInfoDescription=Ondaero Setup
VersionInfoProductName=Ondaero
#ifdef Sign
; The release's signature (.github/workflows/release.yml): on the uninstaller as on the setup.
SignTool=ondaero
#endif

[Messages]
WinVersionTooLowError=Ondaero needs Windows 10 (version 2004 or newer) or Windows 11.
WizardInfoBefore=License
InfoBeforeLabel=Ondaero is free software: you may use, share and change it under the GNU General Public License, version 3 or later.
InfoBeforeClickLabel=There is nothing to accept. Click Next to go on.

[Tasks]
; On by default: Ondaero is part of the desktop (GNOME's starts with GNOME), and a Windows tray app is expected to be
; there after a restart. Asked on the first install only: later, Ondaero's own "Start with Windows" (its icon's menu,
; Settings) is yours, and an update never changes it.
Name: "startup"; Description: "Start Ondaero when you sign in to Windows"; Check: IsFirstInstall

[Files]
Source: "{#Source}\ondaero.exe"; DestDir: "{app}"; Flags: ignoreversion
#ifdef Identity
; A signed release's identity package, and its pictures: its files are Ondaero's folder's (Windows shows them in its
; privacy settings).
Source: "{#Identity}"; DestDir: "{app}"; DestName: "Ondaero-identity.msix"; Flags: ignoreversion
Source: "identity\Assets\*.png"; DestDir: "{app}\Assets"; Flags: ignoreversion
#endif
Source: "..\..\LICENSE"; DestDir: "{app}"; DestName: "LICENSE.txt"; Flags: ignoreversion
; The notices of what ondaero.exe carries of others': the icons (Hairline Icons, the calendar's and the sparkle's
; Lucide shapes) and the assistant's face (bloub's expressions, open-bot-avatar's objects).
Source: "notices\NOTICE-hairline-icons.txt"; DestDir: "{app}"; Flags: ignoreversion
Source: "notices\NOTICE-lucide.txt"; DestDir: "{app}"; Flags: ignoreversion
Source: "notices\NOTICE-bloub.txt"; DestDir: "{app}"; Flags: ignoreversion
Source: "notices\NOTICE-open-bot-avatar.txt"; DestDir: "{app}"; Flags: ignoreversion

[InstallDelete]
; From before Ondaero on Windows was set in Windows' own type: the licence of a font it no longer carries.
Type: files; Name: "{app}\Inter-LICENSE.txt"
; From when the assistant on Windows listened (to Ondaero 1.8.2): its speech to text and the model it downloaded.
Type: files; Name: "{app}\isle-whisper.exe"
Type: filesandordirs; Name: "{localappdata}\Ondaero\models"

[Icons]
Name: "{userprograms}\Ondaero"; Filename: "{app}\ondaero.exe"; Parameters: "--tasks"; Comment: "Tasks, and the island at the top of the screen"

[Registry]
; As Ondaero's own "Start with Windows" sets it.
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\Run"; ValueType: string; ValueName: "Ondaero"; ValueData: """{app}\ondaero.exe"""; Tasks: startup; Flags: uninsdeletevalue
; Turned off in Task Manager's Startup apps by an earlier install: on again, as just asked.
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run"; ValueType: none; ValueName: "Ondaero"; Tasks: startup; Flags: deletevalue dontcreatekey

; A link to a task (ondaero://task/<id>) opens it here (win/mod.rs, task_asked).
Root: HKCU; Subkey: "Software\Classes\ondaero"; ValueType: string; ValueName: ""; ValueData: "URL:Ondaero"; Flags: uninsdeletekey
Root: HKCU; Subkey: "Software\Classes\ondaero"; ValueType: string; ValueName: "URL Protocol"; ValueData: ""
Root: HKCU; Subkey: "Software\Classes\ondaero\shell\open\command"; ValueType: string; ValueName: ""; ValueData: """{app}\ondaero.exe"" ""%1"""

[Run]
; Installed by hand: offered, on. Installed quietly (Ondaero's own Update, winget): started again only if an Ondaero was
; running, as it was closed for the install.
Filename: "{app}\ondaero.exe"; Parameters: "--tasks"; Description: "Start Ondaero"; Flags: nowait postinstall skipifsilent runasoriginaluser
Filename: "{app}\ondaero.exe"; Flags: nowait runasoriginaluser; Check: StartsQuietly

[UninstallRun]
; Ondaero closed first (CurUninstallStepChanged). Its identity package taken away while its folder is still there.
Filename: "{app}\ondaero.exe"; Parameters: "--forget-identity"; Flags: runhidden waituntilterminated; RunOnceId: "ForgetIdentity"
; Its hooks taken out of Claude Code's and Codex's settings, so they never call an Ondaero that is gone.
Filename: "{app}\ondaero.exe"; Parameters: "--unhook-all"; Flags: runhidden waituntilterminated; RunOnceId: "Unhook"

[UninstallDelete]
; Setups Ondaero downloaded to update itself: nothing of yours.
Type: filesandordirs; Name: "{localappdata}\Ondaero\updates"
Type: dirifempty; Name: "{localappdata}\Ondaero"
; The shortcut Ondaero's Settings put on the desktop.
Type: files; Name: "{userdesktop}\Ondaero.lnk"
Type: dirifempty; Name: "{app}"

[Code]
const
  { The running Ondaero holds this from its start to its end (win/mod.rs), and its island is a window of this class. }
  IsleMutex = 'Local\Ondaero.app';
  IsleWindow = 'OndaeroIsland';
  WM_CLOSE = $0010;
  RunKey = 'Software\Microsoft\Windows\CurrentVersion\Run';
  ApprovedKey = 'Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run';
  UninstallKey = 'Software\Microsoft\Windows\CurrentVersion\Uninstall\{{#Id}}_is1';

var
  { Whether an Ondaero was running when Setup closed it, and whether the install went through. }
  IsleWasRunning: Boolean;
  Installed: Boolean;

function GetWindowThreadProcessId(Wnd: HWND; var ProcessId: DWORD): DWORD;
  external 'GetWindowThreadProcessId@user32.dll stdcall';

{ Whether Ondaero isn't installed yet (not an update, nor a reinstall). }
function IsFirstInstall(): Boolean;
begin
  Result := not RegKeyExists(HKEY_CURRENT_USER, UninstallKey);
end;

{ Whether to start Ondaero after a quiet install: only if one was running. }
function StartsQuietly(): Boolean;
begin
  Result := WizardSilent and IsleWasRunning;
end;

{ The next number of a version ("1.10.0"), taken off its front; 0 when there is none. }
function NextNumber(var Rest: String): Integer;
var
  Dot: Integer;
begin
  Dot := Pos('.', Rest);
  if Dot = 0 then
  begin
    Result := StrToIntDef(Rest, 0);
    Rest := '';
  end
  else
  begin
    Result := StrToIntDef(Copy(Rest, 1, Dot - 1), 0);
    Rest := Copy(Rest, Dot + 1, Length(Rest));
  end;
end;

{ 1 when version A is newer than B, -1 when older, 0 when the same, number by number (a test version's
  "-beta.1" left out). }
function CompareVersions(A, B: String): Integer;
var
  I, X, Y: Integer;
begin
  if Pos('-', A) > 0 then
    A := Copy(A, 1, Pos('-', A) - 1);
  if Pos('-', B) > 0 then
    B := Copy(B, 1, Pos('-', B) - 1);
  Result := 0;
  for I := 1 to 4 do
  begin
    X := NextNumber(A);
    Y := NextNumber(B);
    if X <> Y then
    begin
      if X > Y then
        Result := 1
      else
        Result := -1;
      Exit;
    end;
  end;
end;

{ An older setup run by hand over a newer Ondaero asks first. Run quietly (winget asked for that version), it goes on. }
function InitializeSetup(): Boolean;
var
  Current: String;
begin
  Result := True;
  if not WizardSilent and RegQueryStringValue(HKEY_CURRENT_USER, UninstallKey, 'DisplayVersion', Current) and
    (CompareVersions(Current, '{#Version}') > 0) then
    Result := SuppressibleMsgBox('Ondaero ' + Current + ' is installed, which is newer than this setup''s ' +
      '{#Version}. Put Ondaero {#Version} in its place?', mbConfirmation, MB_YESNO or MB_DEFBUTTON2, IDNO) = IDYES;
end;

{ Whether an Ondaero runs in this session: it holds its mutex from its start to its end. }
function IsleRuns(): Boolean;
begin
  Result := CheckForMutexes(IsleMutex);
end;

{ Waits up to Millis for Ondaero to be gone; whether it is. }
function IsleGone(Millis: Integer): Boolean;
var
  Waited: Integer;
begin
  Waited := 0;
  while IsleRuns() and (Waited < Millis) do
  begin
    Sleep(100);
    Waited := Waited + 100;
  end;
  Result := not IsleRuns();
end;

{ Closes a running Ondaero, from wherever it runs: as its own Quit does (its window closed, so it puts everything away
  and takes its icon out of the notification area), and ended as Task Manager ends it only if it doesn't answer in
  ten seconds. Whether it is gone. }
function CloseIsle(): Boolean;
var
  Wnd: HWND;
  Pid: DWORD;
  Code: Integer;
begin
  Result := True;
  if not IsleRuns() then
    Exit;
  Wnd := FindWindowByClassName(IsleWindow);
  if Wnd <> 0 then
  begin
    Log('Closing the running Ondaero.');
    PostMessage(Wnd, WM_CLOSE, 0, 0);
    if IsleGone(10000) then
      Exit;
    Wnd := FindWindowByClassName(IsleWindow);
    Pid := 0;
    if (Wnd <> 0) and (GetWindowThreadProcessId(Wnd, Pid) <> 0) and (Pid <> 0) then
    begin
      Log('Ondaero did not close: ending it.');
      Exec(ExpandConstant('{sys}\taskkill.exe'), '/F /PID ' + IntToStr(Pid), '', SW_HIDE, ewWaitUntilTerminated, Code);
    end;
    { Its window gone, it is ending, and an ending process can't be ended sooner: Ondaero 1.8.2, once its assistant
      had been opened, took 7 to 28 s to end on a busy PC. Waited for, rather than the update given up. }
    Result := IsleGone(60000);
    Exit;
  end;
  { Starting (its window not made yet): a moment more. }
  Result := IsleGone(5000);
end;

{ Called once you click Install, before Windows is asked which programs hold Ondaero's files. }
function PrepareToInstall(var NeedsRestart: Boolean): String;
begin
  Result := '';
  IsleWasRunning := IsleRuns();
  if not CloseIsle() then
    Result := 'Ondaero is still running. Quit it from its icon in the notification area (Quit Ondaero), then run ' +
      'Setup again.';
end;

procedure CurStepChanged(CurStep: TSetupStep);
begin
  if CurStep = ssPostInstall then
    Installed := True;
end;

{ An install that didn't go through after Ondaero was closed for it: the Ondaero in place started again, as it was. }
procedure DeinitializeSetup();
var
  Code: Integer;
begin
  // Nested: the app's folder is known only once Setup got as far as closing Ondaero.
  if IsleWasRunning and not Installed then
    if FileExists(ExpandConstant('{app}\ondaero.exe')) then
      ExecAsOriginalUser(ExpandConstant('{app}\ondaero.exe'), '', '', SW_SHOWNORMAL, ewNoWait, Code);
end;

procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
var
  Code: Integer;
  Command: String;
begin
  if CurUninstallStep = usUninstall then
  begin
    { Ondaero closed before its files go; one that can't be closed is ended, as the uninstall can't wait for it. }
    if not CloseIsle() then
      Exec(ExpandConstant('{sys}\taskkill.exe'), '/F /IM ondaero.exe', '', SW_HIDE, ewWaitUntilTerminated, Code);
  end
  else if CurUninstallStep = usPostUninstall then
  begin
    { Ondaero's own Run entry (its "Start with Windows"), when it starts this Ondaero, and Task Manager's record of it. }
    if RegQueryStringValue(HKEY_CURRENT_USER, RunKey, 'Ondaero', Command) and
      (Pos(Lowercase(ExpandConstant('{app}\ondaero.exe')), Lowercase(Command)) > 0) then
      RegDeleteValue(HKEY_CURRENT_USER, RunKey, 'Ondaero');
    if not RegValueExists(HKEY_CURRENT_USER, RunKey, 'Ondaero') then
      RegDeleteValue(HKEY_CURRENT_USER, ApprovedKey, 'Ondaero');
    { Kept unless you say otherwise (and always when uninstalled quietly): installed again, Ondaero is as it was. }
    if SuppressibleMsgBox('Remove your Ondaero settings, reminders and events, and what Ondaero keeps on this computer ' +
      '(clipboard history, lyrics) too?' + #13#10#13#10 + 'Choose No to find them as they were ' +
      'if you install Ondaero again.', mbConfirmation, MB_YESNO or MB_DEFBUTTON2, IDNO) = IDYES then
    begin
      DelTree(ExpandConstant('{userappdata}\Ondaero'), True, True, True);
      DelTree(ExpandConstant('{localappdata}\Ondaero'), True, True, True);
    end;
  end;
end;
