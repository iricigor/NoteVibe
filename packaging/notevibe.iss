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
WizardStyle=modern
UninstallDisplayIcon={app}\notevibe.exe
CloseApplications=yes

[Tasks]
Name: "desktopicon"; Description: "Create a desktop shortcut"; GroupDescription: "Shortcuts:"; Flags: unchecked

[Files]
Source: "..\dist\NoteVibe\*"; DestDir: "{app}"; Flags: ignoreversion recursesubdirs createallsubdirs

[Icons]
Name: "{group}\NoteVibe"; Filename: "{app}\notevibe.exe"
Name: "{autodesktop}\NoteVibe"; Filename: "{app}\notevibe.exe"; Tasks: desktopicon

[Run]
Filename: "{app}\notevibe.exe"; Description: "Launch NoteVibe"; Flags: nowait postinstall skipifsilent
