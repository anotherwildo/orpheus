; The Windows installer (Inno Setup): the app, and the CLAP and VST3 plugins.
;   iscc /DVersion=0.2.0 packaging\windows\Orpheus.iss
; expects dist\windows (Orpheus.exe, Orpheus.clap, Orpheus.vst3)

[Setup]
AppId={{8E27B1D4-6A3F-4C95-B7E0-51F9A2D86C3B}
AppName=Orpheus
AppVersion={#Version}
AppVerName=Orpheus {#Version}
AppPublisher=William Maitland
AppPublisherURL=https://williammaitland.net/apps.html
AppSupportURL=https://github.com/anotherwildo/orpheus/issues
SourceDir=..\..
OutputDir=dist
OutputBaseFilename=Orpheus-{#Version}-Windows-Setup
DefaultDirName={autopf}\Orpheus
DefaultGroupName=Orpheus
DisableProgramGroupPage=yes
UninstallDisplayIcon={app}\Orpheus.exe
SetupIconFile=packaging\windows\orpheus.ico
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
PrivilegesRequired=admin
MinVersion=10.0.17763
Compression=lzma2
SolidCompression=yes
WizardStyle=modern

[Types]
Name: "full"; Description: "The app and the plugins"
Name: "custom"; Description: "Choose what to install"; Flags: iscustom

[Components]
Name: "app"; Description: "Orpheus app"; Types: full custom
Name: "clap"; Description: "CLAP plugin (for DAWs that use CLAP)"; Types: full custom
Name: "vst3"; Description: "VST3 plugin (most DAWs)"; Types: full custom

[Tasks]
Name: "desktopicon"; Description: "Add a desktop shortcut"; Components: app; Flags: unchecked

[Files]
Source: "dist\windows\Orpheus.exe"; DestDir: "{app}"; Components: app; Flags: ignoreversion
Source: "LICENSE"; DestDir: "{app}"; DestName: "LICENSE.txt"; Flags: ignoreversion
Source: "dist\windows\Orpheus.clap"; DestDir: "{commoncf64}\CLAP"; Components: clap; Flags: ignoreversion
Source: "dist\windows\Orpheus.vst3\*"; DestDir: "{commoncf64}\VST3\Orpheus.vst3"; Components: vst3; Flags: recursesubdirs ignoreversion

[Icons]
Name: "{autoprograms}\Orpheus"; Filename: "{app}\Orpheus.exe"; Components: app
Name: "{autodesktop}\Orpheus"; Filename: "{app}\Orpheus.exe"; Tasks: desktopicon

[Run]
Filename: "{app}\Orpheus.exe"; Description: "Open Orpheus"; Components: app; Flags: nowait postinstall skipifsilent
