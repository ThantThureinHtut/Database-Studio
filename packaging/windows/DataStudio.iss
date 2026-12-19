#ifndef PayloadDir
  #error Supply the verified portable archive's DataStudio folder with /DPayloadDir.
#endif

#ifndef ReleaseVersion
  #define ReleaseVersion "0.1.0-preview.1"
#endif
#ifndef FileVersion
  #define FileVersion "0.1.0.1"
#endif

[Setup]
AppId={{98601820-CAAA-4AAC-A1FB-D5636BFACAE4}
AppName=DataStudio
AppVersion={#ReleaseVersion}
AppPublisher=DataStudio contributors
AppPublisherURL=https://github.com/ThantThureinHtut/Database-Studio
AppSupportURL=https://github.com/ThantThureinHtut/Database-Studio/issues
AppUpdatesURL=https://github.com/ThantThureinHtut/Database-Studio/releases
VersionInfoVersion={#FileVersion}
VersionInfoDescription=DataStudio Setup
DefaultDirName={localappdata}\Programs\DataStudio
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
ArchitecturesAllowed=x64os
ArchitecturesInstallIn64BitMode=x64os
MinVersion=10.0.22000
UninstallDisplayIcon={app}\DataStudio.ico
SetupIconFile=DataStudio.ico
OutputBaseFilename=DataStudio-{#ReleaseVersion}-windows-x64-setup
Compression=lzma2
SolidCompression=yes
WizardStyle=modern

[Files]
Source: "{#PayloadDir}\DataStudio.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "DataStudio.ico"; DestDir: "{app}"
Source: "{#PayloadDir}\LICENSE"; DestDir: "{app}"
Source: "{#PayloadDir}\LICENSE-LUCIDE"; DestDir: "{app}"
Source: "{#PayloadDir}\LICENSE-SYNTAX"; DestDir: "{app}"
Source: "{#PayloadDir}\LICENSE-JETBRAINS-MONO"; DestDir: "{app}"
Source: "{#PayloadDir}\NOTICE-DATABASE-LOGOS.md"; DestDir: "{app}"
#ifndef LegacyPreview
Source: "{#PayloadDir}\NOTICE-THEMES"; DestDir: "{app}"
Source: "{#PayloadDir}\themes\bearded\*"; DestDir: "{app}\themes\bearded"; Flags: ignoreversion
#endif

[Icons]
Name: "{userprograms}\DataStudio"; Filename: "{app}\DataStudio.exe"; WorkingDir: "{app}"; IconFilename: "{app}\DataStudio.ico"

[Run]
Filename: "{app}\DataStudio.exe"; Description: "Launch DataStudio"; Flags: nowait postinstall skipifsilent
