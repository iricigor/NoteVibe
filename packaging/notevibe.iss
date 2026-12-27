#if Ver < EncodeVer(6,7,4)
  #error Inno Setup 6.7.4 or later is required
#endif

#ifndef AppVersion
  #define AppVersion "0.1.0"
#endif

[Setup]
AppId={{B0E2A8B6-98DF-48E2-923B-6F251DAD4F20}
AppName=NoteVibe
AppVersion={#AppVersion}
AppPublisher=NoteVibe
AppPublisherURL=https://github.com/iricigor/NoteVibe
DefaultDirName={localappdata}\Programs\NoteVibe
DefaultGroupName=NoteVibe
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
OutputDir=..\dist
OutputBaseFilename=NoteVibe-{#AppVersion}-windows-x64-setup
Compression=lzma2
SolidCompression=yes
WizardStyle=modern dynamic
SetupIconFile=..\dist\notevibe.ico
UninstallDisplayIcon={app}\notevibe.exe
CloseApplications=yes
ChangesAssociations=yes

[Tasks]
Name: "desktopicon"; Description: "Create a desktop shortcut"; GroupDescription: "Shortcuts:"; Flags: unchecked

[Files]
Source: "..\dist\NoteVibe\*"; DestDir: "{app}"; Flags: ignoreversion recursesubdirs createallsubdirs

[Icons]
Name: "{group}\NoteVibe"; Filename: "{app}\notevibe.exe"
Name: "{autodesktop}\NoteVibe"; Filename: "{app}\notevibe.exe"; Tasks: desktopicon

[Registry]
Root: HKCU; Subkey: "Software\Classes\NoteVibe.Document"; ValueType: string; ValueData: "NoteVibe document"; Flags: uninsdeletekey
Root: HKCU; Subkey: "Software\Classes\NoteVibe.Document\DefaultIcon"; ValueType: string; ValueData: """{app}\notevibe.exe"",0"
Root: HKCU; Subkey: "Software\Classes\NoteVibe.Document\shell\open\command"; ValueType: string; ValueData: """{app}\notevibe.exe"" ""%1"""
Root: HKCU; Subkey: "Software\Classes\.txt\OpenWithProgids"; ValueType: string; ValueName: "NoteVibe.Document"; ValueData: ""; Flags: uninsdeletevalue
Root: HKCU; Subkey: "Software\Classes\.md\OpenWithProgids"; ValueType: string; ValueName: "NoteVibe.Document"; ValueData: ""; Flags: uninsdeletevalue
Root: HKCU; Subkey: "Software\NoteVibe\Capabilities"; ValueType: string; ValueName: "ApplicationName"; ValueData: "NoteVibe"; Flags: uninsdeletekey
Root: HKCU; Subkey: "Software\NoteVibe\Capabilities"; ValueType: string; ValueName: "ApplicationDescription"; ValueData: "Plain text and Markdown notes"
Root: HKCU; Subkey: "Software\NoteVibe\Capabilities\FileAssociations"; ValueType: string; ValueName: ".txt"; ValueData: "NoteVibe.Document"
Root: HKCU; Subkey: "Software\NoteVibe\Capabilities\FileAssociations"; ValueType: string; ValueName: ".md"; ValueData: "NoteVibe.Document"
Root: HKCU; Subkey: "Software\RegisteredApplications"; ValueType: string; ValueName: "NoteVibe"; ValueData: "Software\NoteVibe\Capabilities"; Flags: uninsdeletevalue

[Run]
Filename: "{app}\notevibe.exe"; Description: "Launch NoteVibe"; Flags: nowait postinstall skipifsilent
