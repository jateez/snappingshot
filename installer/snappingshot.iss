; Per-user Windows installer for Snappingshot (no admin privileges required).
; Built in CI via Inno Setup 6 (`ISCC.exe`):
;   ISCC /DMyAppVersion=0.1.2 /DMyExePath=target\x86_64-pc-windows-msvc\release\snappingshot.exe /DMyOutputDir=dist /DMyOutputBaseFilename=Snappingshot-x64-setup installer\snappingshot.iss

#ifndef MyAppVersion
  #define MyAppVersion "0.1.2"
#endif
#ifndef MyExePath
  #define MyExePath "..\target\release\snappingshot.exe"
#endif
#ifndef MyOutputDir
  #define MyOutputDir "..\dist"
#endif
#ifndef MyOutputBaseFilename
  #define MyOutputBaseFilename "Snappingshot-x64-setup"
#endif

[Setup]
AppId={{9B5E2F10-6C48-41D7-B3A9-5E7D2C8A4F03}
AppName=Snappingshot
AppVersion={#MyAppVersion}
AppVerName=Snappingshot {#MyAppVersion}
AppPublisher=jateez
AppPublisherURL=https://github.com/jateez/snappingshot
AppSupportURL=https://github.com/jateez/snappingshot/issues
DefaultDirName={localappdata}\Programs\Snappingshot
DefaultGroupName=Snappingshot
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
OutputDir={#MyOutputDir}
OutputBaseFilename={#MyOutputBaseFilename}
SetupIconFile=..\assets\app.ico
UninstallDisplayIcon={app}\Snappingshot.exe
UninstallDisplayName=Snappingshot
Compression=lzma2/ultra64
SolidCompression=yes
WizardStyle=modern
CloseApplications=force
RestartApplications=no

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"

[Tasks]
Name: "autostart"; Description: "Start with Windows and bind Win+Shift+S"; GroupDescription: "Startup:"
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked

[Files]
Source: "{#MyExePath}"; DestDir: "{app}"; DestName: "Snappingshot.exe"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\Snappingshot"; Filename: "{app}\Snappingshot.exe"; WorkingDir: "{app}"; Comment: "Minimalist keyboard-driven screen snipping"
Name: "{autodesktop}\Snappingshot"; Filename: "{app}\Snappingshot.exe"; WorkingDir: "{app}"; Tasks: desktopicon

[Registry]
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\App Paths\Snappingshot.exe"; ValueType: string; ValueName: ""; ValueData: "{app}\Snappingshot.exe"; Flags: uninsdeletekey
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\App Paths\Snappingshot.exe"; ValueType: string; ValueName: "Path"; ValueData: "{app}"; Flags: uninsdeletekey

[Run]
Filename: "{app}\Snappingshot.exe"; Parameters: "install"; Flags: runhidden nowait; Tasks: autostart

[UninstallRun]
Filename: "{app}\Snappingshot.exe"; Parameters: "uninstall"; Flags: runhidden; RunOnceId: "SnappingshotUninstall"
