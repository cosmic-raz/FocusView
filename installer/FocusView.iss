; FocusView Windows Installer (Inno Setup 6)
; Builds FocusView-<version>-Setup.exe with native Windows Default Apps,
; Open With, Start Menu, and Add/Remove Programs integration.

#define MyAppName "FocusView"
#define MyAppVersion "1.0.3"
#define MyAppPublisher "cosmic-raz"
#define MyAppURL "https://github.com/cosmic-raz/FocusView"
#define MyAppExeName "FocusView.exe"
#define MyProgId "FocusView.Media.1"

#ifndef MyVcRedistDir
  #if FileExists("..\target\release\vcruntime140.dll")
    #define MyVcRedistDir "..\target\release"
  #elif FileExists("C:\Program Files (x86)\Microsoft Visual Studio\2022\BuildTools\VC\Redist\MSVC\14.44.35112\x64\Microsoft.VC143.CRT\vcruntime140.dll")
    #define MyVcRedistDir "C:\Program Files (x86)\Microsoft Visual Studio\2022\BuildTools\VC\Redist\MSVC\14.44.35112\x64\Microsoft.VC143.CRT"
  #else
    #define MyVcRedistDir GetEnv("SystemRoot") + "\System32"
  #endif
#endif

#ifndef MyLibmpvPath
  #if FileExists("..\target\release\libmpv-2.dll")
    #define MyLibmpvPath "..\target\release\libmpv-2.dll"
  #elif FileExists(GetEnv("LOCALAPPDATA") + "\FocusViewRust\components\media\libmpv-2.dll")
    #define MyLibmpvPath GetEnv("LOCALAPPDATA") + "\FocusViewRust\components\media\libmpv-2.dll"
  #elif FileExists(GetEnv("LOCALAPPDATA") + "\FocusView\components\media\libmpv-2.dll")
    #define MyLibmpvPath GetEnv("LOCALAPPDATA") + "\FocusView\components\media\libmpv-2.dll"
  #endif
#endif

[Setup]
AppId={{B48E7A26-8D1E-4D63-A5F3-7C93B8E2C1A0}
AppName={#MyAppName}
AppVersion={#MyAppVersion}
AppVerName={#MyAppName} {#MyAppVersion}
AppPublisher={#MyAppPublisher}
AppPublisherURL={#MyAppURL}
AppSupportURL={#MyAppURL}/issues
AppUpdatesURL={#MyAppURL}/releases
DefaultDirName={autopf}\{#MyAppName}
DefaultGroupName={#MyAppName}
AllowNoIcons=yes
LicenseFile=..\LICENSE
PrivilegesRequired=lowest
PrivilegesRequiredOverridesAllowed=dialog
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
OutputDir=..\artifacts\v{#MyAppVersion}
OutputBaseFilename=FocusView-{#MyAppVersion}-Setup
SetupIconFile=..\assets\focusview.ico
UninstallDisplayIcon={app}\{#MyAppExeName}
UninstallDisplayName={#MyAppName}
Compression=lzma2/ultra64
SolidCompression=yes
WizardStyle=modern
ChangesAssociations=yes
CloseApplications=yes
RestartApplications=no

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked
Name: "registerapps"; Description: "Register FocusView with Windows Default Apps and ""Open with"" menu"; GroupDescription: "File integration:"

[Files]
Source: "..\target\release\{#MyAppExeName}"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\target\release\focusview_filmstrip_component.dll"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#MyVcRedistDir}\vcruntime140.dll"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#MyVcRedistDir}\vcruntime140_1.dll"; DestDir: "{app}"; Flags: ignoreversion
#ifdef MyLibmpvPath
Source: "{#MyLibmpvPath}"; DestName: "libmpv-2.dll"; DestDir: "{app}"; Flags: ignoreversion
#else
  #error "Turnkey FocusView installer requires libmpv-2.dll (place in target\release\ or pass /DMyLibmpvPath=...)"
#endif
Source: "..\README.md"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\LICENSE"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\NOTICE"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\THIRD-PARTY-NOTICES.md"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\third_party\*"; DestDir: "{app}\third_party"; Flags: ignoreversion
Source: "..\third_party\eframe\LICENSE-MIT"; DestDir: "{app}\third_party\eframe"; Flags: ignoreversion
Source: "..\third_party\eframe\LICENSE-APACHE"; DestDir: "{app}\third_party\eframe"; Flags: ignoreversion
Source: "..\third_party\eframe\SOURCE.md"; DestDir: "{app}\third_party\eframe"; Flags: ignoreversion
Source: "..\third_party\turbojpeg-sys\LICENSE"; DestDir: "{app}\third_party\turbojpeg-sys"; Flags: ignoreversion
Source: "..\third_party\turbojpeg-sys\UNLICENSE"; DestDir: "{app}\third_party\turbojpeg-sys"; Flags: ignoreversion

[Icons]
Name: "{group}\{#MyAppName}"; Filename: "{app}\{#MyAppExeName}"
Name: "{group}\Uninstall {#MyAppName}"; Filename: "{uninstallexe}"
Name: "{autodesktop}\{#MyAppName}"; Filename: "{app}\{#MyAppExeName}"; Tasks: desktopicon

[Registry]
; App Paths so Win+R / Shell can resolve FocusView.exe
Root: HKA; Subkey: "Software\Microsoft\Windows\CurrentVersion\App Paths\{#MyAppExeName}"; ValueType: string; ValueName: ""; ValueData: "{app}\{#MyAppExeName}"; Flags: uninsdeletekey
Root: HKA; Subkey: "Software\Microsoft\Windows\CurrentVersion\App Paths\{#MyAppExeName}"; ValueType: string; ValueName: "Path"; ValueData: "{app}"

; Windows Default Apps (RegisteredApplications + Capabilities)
Root: HKA; Subkey: "Software\RegisteredApplications"; ValueType: string; ValueName: "{#MyAppName}"; ValueData: "Software\{#MyAppName}\Capabilities"; Tasks: registerapps; Flags: uninsdeletevalue
Root: HKA; Subkey: "Software\{#MyAppName}"; Flags: uninsdeletekey; Tasks: registerapps
Root: HKA; Subkey: "Software\{#MyAppName}\Capabilities"; ValueType: string; ValueName: "ApplicationName"; ValueData: "{#MyAppName}"; Tasks: registerapps
Root: HKA; Subkey: "Software\{#MyAppName}\Capabilities"; ValueType: string; ValueName: "ApplicationDescription"; ValueData: "Fast native Windows image, video, and audio viewer, editor, and AI workspace."; Tasks: registerapps
Root: HKA; Subkey: "Software\{#MyAppName}\Capabilities"; ValueType: string; ValueName: "ApplicationIcon"; ValueData: """{app}\{#MyAppExeName}"",0"; Tasks: registerapps
Root: HKA; Subkey: "Software\{#MyAppName}\Capabilities"; ValueType: string; ValueName: "ApplicationPath"; ValueData: "{app}\{#MyAppExeName}"; Tasks: registerapps

; ProgID handler
Root: HKA; Subkey: "Software\Classes\{#MyProgId}"; ValueType: string; ValueName: ""; ValueData: "FocusView Media File"; Flags: uninsdeletekey; Tasks: registerapps
Root: HKA; Subkey: "Software\Classes\{#MyProgId}\DefaultIcon"; ValueType: string; ValueName: ""; ValueData: """{app}\{#MyAppExeName}"",0"; Tasks: registerapps
Root: HKA; Subkey: "Software\Classes\{#MyProgId}\shell\open\command"; ValueType: string; ValueName: ""; ValueData: """{app}\{#MyAppExeName}"" ""%1"""; Tasks: registerapps

; Applications\FocusView.exe ("Open with" menu)
Root: HKA; Subkey: "Software\Classes\Applications\{#MyAppExeName}"; ValueType: string; ValueName: "FriendlyAppName"; ValueData: "{#MyAppName}"; Flags: uninsdeletekey; Tasks: registerapps
Root: HKA; Subkey: "Software\Classes\Applications\{#MyAppExeName}\DefaultIcon"; ValueType: string; ValueName: ""; ValueData: """{app}\{#MyAppExeName}"",0"; Tasks: registerapps
Root: HKA; Subkey: "Software\Classes\Applications\{#MyAppExeName}\shell\open\command"; ValueType: string; ValueName: ""; ValueData: """{app}\{#MyAppExeName}"" ""%1"""; Tasks: registerapps

; Register all supported image, RAW, video, and audio extensions in Capabilities + Open With + OpenWithProgids
#define RegisterExt(str Ext) \
  "Root: HKA; Subkey: ""Software\" + MyAppName + "\Capabilities\FileAssociations""; ValueType: string; ValueName: """ + Ext + """; ValueData: """ + MyProgId + """; Tasks: registerapps" + NewLine + \
  "Root: HKA; Subkey: ""Software\Classes\Applications\" + MyAppExeName + "\SupportedTypes""; ValueType: string; ValueName: """ + Ext + """; ValueData: """"; Tasks: registerapps" + NewLine + \
  "Root: HKA; Subkey: ""Software\Classes\" + Ext + "\OpenWithProgids""; ValueType: string; ValueName: """ + MyProgId + """; ValueData: """"; Flags: uninsdeletevalue; Tasks: registerapps" + NewLine

; Native & modern still/animated image formats
#emit RegisterExt(".jpg")
#emit RegisterExt(".jpeg")
#emit RegisterExt(".jpe")
#emit RegisterExt(".jfif")
#emit RegisterExt(".png")
#emit RegisterExt(".webp")
#emit RegisterExt(".gif")
#emit RegisterExt(".bmp")
#emit RegisterExt(".dib")
#emit RegisterExt(".tif")
#emit RegisterExt(".tiff")
#emit RegisterExt(".ico")
#emit RegisterExt(".avif")
#emit RegisterExt(".jxl")
#emit RegisterExt(".heic")
#emit RegisterExt(".heif")

; Camera RAW formats
#emit RegisterExt(".dng")
#emit RegisterExt(".cr2")
#emit RegisterExt(".cr3")
#emit RegisterExt(".nef")
#emit RegisterExt(".nrw")
#emit RegisterExt(".arw")
#emit RegisterExt(".srf")
#emit RegisterExt(".sr2")
#emit RegisterExt(".orf")
#emit RegisterExt(".raf")
#emit RegisterExt(".rw2")
#emit RegisterExt(".pef")
#emit RegisterExt(".rwl")
#emit RegisterExt(".3fr")
#emit RegisterExt(".erf")
#emit RegisterExt(".kdc")
#emit RegisterExt(".mef")
#emit RegisterExt(".mos")
#emit RegisterExt(".mrw")
#emit RegisterExt(".x3f")

; Video formats (on-demand Media Playback)
#emit RegisterExt(".mp4")
#emit RegisterExt(".m4v")
#emit RegisterExt(".mkv")
#emit RegisterExt(".webm")
#emit RegisterExt(".mov")
#emit RegisterExt(".avi")
#emit RegisterExt(".wmv")
#emit RegisterExt(".asf")
#emit RegisterExt(".ts")
#emit RegisterExt(".m2ts")
#emit RegisterExt(".mts")
#emit RegisterExt(".flv")
#emit RegisterExt(".mpg")
#emit RegisterExt(".mpeg")
#emit RegisterExt(".ogv")
#emit RegisterExt(".vob")
#emit RegisterExt(".mxf")
#emit RegisterExt(".3gp")

; Audio formats (on-demand Media Playback)
#emit RegisterExt(".mp3")
#emit RegisterExt(".flac")
#emit RegisterExt(".wav")
#emit RegisterExt(".m4a")
#emit RegisterExt(".m4b")
#emit RegisterExt(".aac")
#emit RegisterExt(".ogg")
#emit RegisterExt(".oga")
#emit RegisterExt(".opus")
#emit RegisterExt(".wma")
#emit RegisterExt(".ac3")
#emit RegisterExt(".eac3")
#emit RegisterExt(".dts")
#emit RegisterExt(".mka")
#emit RegisterExt(".aiff")
#emit RegisterExt(".aif")
#emit RegisterExt(".alac")
#emit RegisterExt(".wv")
#emit RegisterExt(".ape")
#emit RegisterExt(".dsf")
#emit RegisterExt(".amr")

[Run]
Filename: "{app}\{#MyAppExeName}"; Description: "{cm:LaunchProgram,{#StringChange(MyAppName, '&', '&&')}}"; Flags: nowait postinstall skipifsilent
Filename: "ms-settings:defaultapps"; Description: "Open Windows Default Apps settings to set FocusView as default viewer"; Flags: shellexec nowait postinstall skipifsilent unchecked; Tasks: registerapps

[Code]
procedure RequestExistingInstanceQuit();
var
  ExePath: String;
  MS, LS: Cardinal;
  ResultCode: Integer;
begin
  ExePath := ExpandConstant('{app}\{#MyAppExeName}');
  if FileExists(ExePath) then
  begin
    if GetVersionNumbers(ExePath, MS, LS) and ((MS > $00010000) or ((MS = $00010000) and (LS >= $00030000))) then
    begin
      if Exec(ExePath, '--quit', '', SW_HIDE, ewWaitUntilTerminated, ResultCode) then
        Sleep(250);
    end
    else
    begin
      { Pre-1.0.3 builds treated '--quit' as a file path; terminate old tray instance cleanly before upgrading. }
      if Exec(ExpandConstant('{sys}\taskkill.exe'), '/F /IM {#MyAppExeName}', '', SW_HIDE, ewWaitUntilTerminated, ResultCode) then
        Sleep(250);
    end;
  end;
end;

function PrepareToInstall(var NeedsRestart: Boolean): String;
begin
  NeedsRestart := False;
  RequestExistingInstanceQuit();
  Result := '';
end;

function InitializeUninstall(): Boolean;
begin
  RequestExistingInstanceQuit();
  Result := True;
end;

procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
begin
  if CurUninstallStep = usUninstall then
  begin
    RegDeleteValue(HKEY_CURRENT_USER, 'Software\Microsoft\Windows\CurrentVersion\Run', 'FocusView');
    RegDeleteValue(HKEY_CURRENT_USER, 'Software\Microsoft\Windows\CurrentVersion\Run', 'FocusViewRust');
    RegDeleteValue(HKEY_CURRENT_USER, 'Software\RegisteredApplications', 'FocusView Rust');
    RegDeleteKeyIncludingSubkeys(HKEY_CURRENT_USER, 'Software\FocusViewRust');
    RegDeleteKeyIncludingSubkeys(HKEY_CURRENT_USER, 'Software\Classes\FocusViewRust.Media.1');
    RegDeleteKeyIncludingSubkeys(HKEY_CURRENT_USER, 'Software\Classes\Applications\focusview-rust.exe');
  end;
end;
