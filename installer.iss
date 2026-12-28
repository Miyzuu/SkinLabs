; The installer of SkinLabs, for Inno Setup 6. CONTRIBUTING.md says how to build it.

#ifndef Exe
  #define Exe "target\release\magnolia.exe"
#endif
; The version of SkinLabs (src/ui/client.rs); the one in the exe is that of its engine.
#define Version "0.1.1"
#define Url "https://github.com/Miyzuu/SkinLabs"

[Setup]
AppId={{7C2B6E0A-5D1F-4C0E-9B57-3E6A2F8D41C9}
AppName=SkinLabs
AppVersion={#Version}
AppPublisher=Miyzuu
AppPublisherURL={#Url}
AppSupportURL={#Url}/issues
AppUpdatesURL={#Url}/releases
VersionInfoVersion={#Version}
; For the current user only: the window keeps its browser data beside the exe, which Program Files forbids.
PrivilegesRequired=lowest
DefaultDirName={autopf}\SkinLabs
DisableProgramGroupPage=yes
MinVersion=10.0
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
; Held by a running SkinLabs (src/single_instance.rs): it must be closed first.
AppMutex=Global\MagnoliaModManager
SetupIconFile=assets\mylabs.ico
UninstallDisplayName=SkinLabs
UninstallDisplayIcon={app}\SkinLabs.exe
WizardStyle=modern
ShowLanguageDialog=no
Compression=lzma2/max
SolidCompression=yes
OutputDir=target\installer
OutputBaseFilename=SkinLabs_Setup_{#Version}
; Signs the setup and the uninstaller: ISCC /DSign "/Ssign=<signing command> $f" installer.iss
#ifdef Sign
SignTool=sign
#endif

[Languages]
Name: "br"; MessagesFile: "compiler:Languages\BrazilianPortuguese.isl"

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; Flags: unchecked

[Files]
Source: "{#Exe}"; DestDir: "{app}"; DestName: "SkinLabs.exe"; Flags: ignoreversion
Source: "LICENSE"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\SkinLabs"; Filename: "{app}\SkinLabs.exe"
Name: "{autodesktop}\SkinLabs"; Filename: "{app}\SkinLabs.exe"; Tasks: desktopicon

[Run]
; SkinLabs updates itself (src/ui/update.rs): it starts again without a question.
Filename: "{app}\SkinLabs.exe"; Flags: shellexec nowait; Check: IsUpdate
Filename: "{app}\SkinLabs.exe"; Description: "{cm:LaunchProgram,SkinLabs}"; Flags: shellexec nowait postinstall skipifsilent

[UninstallDelete]
; The browser data of the window. The library and the settings in %LOCALAPPDATA%\SkinLabs are kept.
Type: filesandordirs; Name: "{app}\SkinLabs.exe.WebView2"

[Code]
const
  WebView2 = 'Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}';

function HasWebView2: Boolean;
var
  Version: String;
begin
  Result := (RegQueryStringValue(HKLM32, 'SOFTWARE\' + WebView2, 'pv', Version)
    or RegQueryStringValue(HKCU, 'Software\' + WebView2, 'pv', Version))
    and (Version <> '') and (Version <> '0.0.0.0');
end;

function IsUpdate: Boolean;
begin
  Result := ExpandConstant('{param:UPDATE|0}') = '1';
end;

function InitializeSetup: Boolean;
var
  Code, Waited: Integer;
begin
  Result := True;
  { The SkinLabs that started this setup is just closing. }
  Waited := 0;
  while IsUpdate and (Waited < 30000) and CheckForMutexes('Global\MagnoliaModManager') do
  begin
    Sleep(100);
    Waited := Waited + 100;
  end;
  if not HasWebView2 then
    if SuppressibleMsgBox('O SkinLabs precisa do Microsoft Edge WebView2 Runtime, que falta neste PC.'
      + #13#10#13#10 + 'Abrir a página de download?', mbConfirmation, MB_YESNO, IDNO) = IDYES then
      ShellExec('open', 'https://go.microsoft.com/fwlink/p/?LinkId=2124703', '', '', SW_SHOWNORMAL, ewNoWait, Code);
end;

{ While mods are in the game, only SkinLabs can put the stock files back. }
function InitializeUninstall: Boolean;
begin
  Result := not FileExists(ExpandConstant('{%LOCALAPPDATA|{localappdata}}\SkinLabs\active_state.json'))
    and not FileExists(ExpandConstant('{app}\.state\active_state.json'));
  if not Result then
    SuppressibleMsgBox('Os mods ainda estão no jogo. Abra o SkinLabs, escolha Sair no ícone da bandeja '
      + 'e desinstale depois.', mbError, MB_OK, IDOK);
end;
