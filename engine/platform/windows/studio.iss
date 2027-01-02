#ifndef AppName
  #error Pass /DAppName=...
#endif

[Setup]
AppId={{{#AppId}}
AppName={#AppName}
AppVersion={#AppVersion}
AppVerName={#AppName} {#AppVersion}
AppPublisher=Asterune Labs
AppPublisherURL=https://asterune.com
AppSupportURL=https://github.com/AsteruneLabs/asterune/issues
AppUpdatesURL=https://asterune.com/download
DefaultDirName={localappdata}\Programs\{#AppName}
DefaultGroupName={#AppName}
DisableProgramGroupPage=yes
DisableDirPage=auto
PrivilegesRequired=lowest
PrivilegesRequiredOverridesAllowed=
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
OutputDir={#OutDir}
OutputBaseFilename={#OutName}
SetupIconFile={#Icon}
UninstallDisplayIcon={app}\{#Launcher}
UninstallDisplayName={#AppName}
Compression=lzma2/ultra64
SolidCompression=yes
WizardStyle=modern dark hidebevels
WizardBackImageFile={#Art}\setup-{#Look}-100.png,{#Art}\setup-{#Look}-150.png,{#Art}\setup-{#Look}-200.png
WizardBackColor=#171425
WizardImageFile=
WizardSmallImageFile=
DisableWelcomePage=no
DisableReadyPage=yes
CloseApplications=yes
RestartApplications=no

[Messages]
SetupWindowTitle=%1

[Files]
Source: "{#Art}\fonts\FunnelDisplay-SemiBold.ttf"; Flags: dontcopy
Source: "{#PlexFonts}\IBMPlexSans-Regular.ttf"; Flags: dontcopy
Source: "{#PlexFonts}\IBMPlexSans-SemiBold.ttf"; Flags: dontcopy
Source: "{#Art}\button-*.png"; Flags: dontcopy
Source: "{#Art}\progress-*.png"; Flags: dontcopy
Source: "{#IconPng}"; DestName: "icon.png"; Flags: dontcopy
Source: "{#Source}\*"; DestDir: "{app}"; Flags: ignoreversion recursesubdirs createallsubdirs

[Registry]
Root: HKCU; Subkey: "Software\Classes\asterune"; ValueType: string; ValueName: ""; ValueData: "URL:Asterune Studio"; Flags: uninsdeletekey
Root: HKCU; Subkey: "Software\Classes\asterune"; ValueType: string; ValueName: "URL Protocol"; ValueData: ""
Root: HKCU; Subkey: "Software\Classes\asterune\DefaultIcon"; ValueType: string; ValueName: ""; ValueData: "{app}\{#Launcher},0"
Root: HKCU; Subkey: "Software\Classes\asterune\shell\open\command"; ValueType: string; ValueName: ""; ValueData: """{app}\{#Launcher}"" open ""%1"""

[Icons]
Name: "{userprograms}\{#AppName}"; Filename: "{app}\{#Launcher}"
Name: "{userdesktop}\{#AppName}"; Filename: "{app}\{#Launcher}"; Check: WantsShortcut

[Run]
Filename: "{app}\{#Launcher}"; Description: "{cm:LaunchProgram,{#AppName}}"; Flags: nowait postinstall skipifsilent

[UninstallDelete]
Type: filesandordirs; Name: "{app}\app-*"
Type: files; Name: "{app}\state.json"
Type: files; Name: "{app}\*.old"
Type: files; Name: "{app}\*.new"
Type: files; Name: "{app}\state.json.tmp"
Type: filesandordirs; Name: "{app}\locks"

[Code]
#include "wizard.iss"
