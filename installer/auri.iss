; Inno Setup script for Auri (.exe installer)
; Build first with: cargo build --release
; Then compile with Inno Setup Compiler (ISCC.exe): iscc installer\auri.iss

#define MyAppName "Auri"
#define MyAppVersion "1.1.0"
#define MyAppPublisher "Chutannn"
#define MyAppURL "https://github.com/Chutannn/Auri_desktop"
#define MyAppExeName "auri.exe"
#define MyAppDescription "Live lyrics and real-time subtitles, docked to your desktop."

[Setup]
AppId={{8F6C2C4D-9B1A-4E2B-8C77-4D6A1F2E9B10}
AppName={#MyAppName}
AppVersion={#MyAppVersion}
AppVerName={#MyAppName} {#MyAppVersion}
AppPublisher={#MyAppPublisher}
AppPublisherURL={#MyAppURL}
AppSupportURL={#MyAppURL}/issues
AppUpdatesURL={#MyAppURL}/releases
VersionInfoCompany={#MyAppPublisher}
VersionInfoProductName={#MyAppName}
VersionInfoProductVersion={#MyAppVersion}
VersionInfoDescription={#MyAppName} Setup — {#MyAppDescription}
UninstallDisplayIcon={app}\{#MyAppExeName}
DefaultDirName={autopf}\{#MyAppName}
DefaultGroupName={#MyAppName}
AllowNoIcons=yes
OutputDir=..\dist
OutputBaseFilename=AuriSetup-{#MyAppVersion}
SetupIconFile=..\assets\auri.ico
Compression=lzma2/ultra64
SolidCompression=yes
WizardStyle=modern
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked
Name: "autostart"; Description: "Start Auri automatically with Windows"; GroupDescription: "Behavior:"; Flags: unchecked
Name: "spicetify"; Description: "Install Spicetify bridge extension (recommended)"; GroupDescription: "Spotify Bridge:"; Check: HasSpicetify

[Files]
Source: "..\target\release\{#MyAppExeName}"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\spicetify\auri.js"; DestDir: "{app}\spicetify"; Flags: ignoreversion
Source: "..\spicetify\auri.js"; DestDir: "{userappdata}\spicetify\Extensions"; Tasks: spicetify; Flags: ignoreversion

[Icons]
Name: "{group}\{#MyAppName}"; Filename: "{app}\{#MyAppExeName}"
Name: "{autodesktop}\{#MyAppName}"; Filename: "{app}\{#MyAppExeName}"; Tasks: desktopicon

[Registry]
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\Run"; ValueType: string; ValueName: "Auri"; ValueData: """{app}\{#MyAppExeName}"""; Flags: uninsdeletevalue; Tasks: autostart

[Run]
Filename: "{app}\{#MyAppExeName}"; Description: "Launch {#MyAppName}"; Flags: nowait postinstall skipifsilent

[Code]
function FindSpicetifyExe(): string;
var
  Candidate: string;
begin
  Candidate := ExpandConstant('{localappdata}\spicetify\spicetify.exe');
  if FileExists(Candidate) then begin
    Result := Candidate;
    exit;
  end;
  Candidate := ExpandConstant('{userappdata}\spicetify\spicetify.exe');
  if FileExists(Candidate) then begin
    Result := Candidate;
    exit;
  end;
  Candidate := ExpandConstant('{%USERPROFILE}\spicetify-cli\spicetify.exe');
  if FileExists(Candidate) then begin
    Result := Candidate;
    exit;
  end;
  Candidate := ExpandConstant('{%USERPROFILE}\.spicetify\spicetify.exe');
  if FileExists(Candidate) then begin
    Result := Candidate;
    exit;
  end;
  Result := '';
end;

function HasSpicetify(): Boolean;
begin
  Result := DirExists(ExpandConstant('{userappdata}\spicetify')) or (FindSpicetifyExe() <> '');
end;

procedure RunSpicetifyCmd(const Args: string);
var
  Exe: string;
  ResultCode: Integer;
begin
  Exe := FindSpicetifyExe();
  if Exe <> '' then
    Exec(Exe, Args, '', SW_HIDE, ewWaitUntilTerminated, ResultCode)
  else
    Exec(ExpandConstant('{cmd}'), '/C spicetify ' + Args, '', SW_HIDE, ewWaitUntilTerminated, ResultCode);
end;

procedure CurStepChanged(CurStep: TSetupStep);
begin
  if (CurStep = ssPostInstall) and WizardIsTaskSelected('spicetify') then begin
    RunSpicetifyCmd('config extensions auri.js');
    RunSpicetifyCmd('apply');
  end;
end;

procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
var
  ExtFile: string;
begin
  if CurUninstallStep = usUninstall then begin
    ExtFile := ExpandConstant('{userappdata}\spicetify\Extensions\auri.js');
    if FileExists(ExtFile) then begin
      RunSpicetifyCmd('config extensions auri.js-');
      DeleteFile(ExtFile);
      RunSpicetifyCmd('apply');
    end;
  end;
end;
