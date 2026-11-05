; Inno Setup script for the SatMasker (Rust) Windows installer.
;
; Run through packaging\build-windows.ps1, which builds the app, stages it in
; dist\SatMasker\ and passes the version and model name:
;     ISCC /DAppVersion=1.3.16 packaging\SatMasker.iss
;
; Output: installer\SatMasker-<version>-setup.exe
;
; Same AppId and install folder as the Python app's installer, so installing
; this one upgrades a Python-based SatMasker in place (its _internal folder
; is removed). Installs per user by default (no admin prompt) into
; %LOCALAPPDATA%\Programs\SatMasker; the first page offers all users instead.

#ifndef AppVersion
  #define AppVersion "0.0.0"
#endif

[Setup]
; AppId identifies the app for upgrades and uninstall - never change it.
AppId={{274E55FF-F89F-48F0-8286-1E52BE7DDEA9}
AppName=SatMasker
AppVersion={#AppVersion}
AppVerName=SatMasker {#AppVersion}
VersionInfoVersion={#AppVersion}
AppPublisher=Loran Hughes (WestwoodAstro.net)
AppPublisherURL=https://westwoodastro.net
AppCopyright=Copyright (C) 2026 Loran Hughes, WestwoodAstro.net
DefaultDirName={autopf}\SatMasker
DefaultGroupName=SatMasker
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
PrivilegesRequiredOverridesAllowed=dialog
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0
WizardStyle=modern
SetupIconFile=..\assets\Sat_Icon.ico
UninstallDisplayIcon={app}\SatMasker.exe
UninstallDisplayName=SatMasker {#AppVersion}
CloseApplications=yes
OutputDir=..\installer
OutputBaseFilename=SatMasker-{#AppVersion}-setup
Compression=lzma2/max
SolidCompression=yes
; Code signing (optional, needs a certificate): define a sign tool named
; "signtool" in the Inno Setup IDE (Tools > Configure Sign Tools), then
; uncomment the next line. The installer and uninstaller are then signed.
; SignTool=signtool

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked

[InstallDelete]
; Leftovers of the Python-based SatMasker, and the previous version's models.
Type: filesandordirs; Name: "{app}\_internal"
Type: filesandordirs; Name: "{app}\Models"

[Files]
Source: "..\dist\SatMasker\*"; DestDir: "{app}"; Flags: ignoreversion recursesubdirs createallsubdirs

[Icons]
; AppUserModelID must match the one set in src\main.rs.
Name: "{autoprograms}\SatMasker"; Filename: "{app}\SatMasker.exe"; AppUserModelID: "WestwoodAstro.SatMasker"
Name: "{autodesktop}\SatMasker"; Filename: "{app}\SatMasker.exe"; AppUserModelID: "WestwoodAstro.SatMasker"; Tasks: desktopicon

[Run]
Filename: "{app}\SatMasker.exe"; Description: "{cm:LaunchProgram,SatMasker}"; Flags: nowait postinstall skipifsilent
