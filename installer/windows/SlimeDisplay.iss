#define MyAppName "SlimeDisplay"
#define MyAppVersion "0.1.5"
#define MyAppPublisher "WhereIsJaeyoon"
#define MyAppURL "https://github.com/whereisjaeyoon/SlimeDisplay"
#define MyAppExeName "slime-display-starter.exe"

[Setup]
AppId={{8E9B7B24-9A1D-4C6B-8D67-51E2E3F0A101}
AppName={#MyAppName}
AppVersion={#MyAppVersion}
AppPublisher={#MyAppPublisher}
AppPublisherURL={#MyAppURL}
AppSupportURL={#MyAppURL}
DefaultDirName={autopf}\{#MyAppName}
DefaultGroupName={#MyAppName}
AllowNoIcons=yes
OutputDir=..\..\dist\installer
OutputBaseFilename=SlimeDisplay-windows-x64-setup
SetupIconFile=..\..\SlimeDisplay-starter\assets\icon.ico
Compression=lzma2
SolidCompression=yes
WizardStyle=modern
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
PrivilegesRequired=admin

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"
Name: "korean"; MessagesFile: "compiler:Languages\Korean.isl"

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"
Name: "vdd"; Description: "Install Virtual Display Driver (MttVDD)"; GroupDescription: "Drivers"; Flags: checkedonce
Name: "firewall"; Description: "Allow SlimeDisplay Server (TCP 8080) through Windows Firewall"; GroupDescription: "Network"; Flags: checkedonce

[Files]
Source: "..\..\dist\windows\slime-display-starter.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\..\dist\windows\slime-display-server.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\..\dist\windows\SlimeDisplay-windows-core.dll"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\..\dist\windows\vdd\*"; DestDir: "{app}\vdd"; Flags: ignoreversion recursesubdirs createallsubdirs
Source: "vdd_settings.xml"; DestDir: "{app}"; Flags: ignoreversion
Source: "vdd_settings.xml"; DestDir: "C:\VirtualDisplayDriver"; Flags: onlyifdoesntexist
Source: "THIRD_PARTY_NOTICES.txt"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{group}\{#MyAppName}"; Filename: "{app}\{#MyAppExeName}"
Name: "{group}\{cm:UninstallProgram,{#MyAppName}}"; Filename: "{uninstallexe}"
Name: "{autodesktop}\{#MyAppName}"; Filename: "{app}\{#MyAppExeName}"; Tasks: desktopicon

[Run]
Filename: "{app}\{#MyAppExeName}"; Parameters: "--install-vdd ""{app}\vdd\MttVDD.inf"""; StatusMsg: "Installing Virtual Display Driver..."; Flags: runhidden waituntilterminated; Tasks: vdd
Filename: "netsh"; Parameters: "advfirewall firewall add rule name=""SlimeDisplay Server"" dir=in action=allow protocol=TCP localport=8080"; Flags: runhidden; Tasks: firewall
Filename: "{app}\{#MyAppExeName}"; Description: "{cm:LaunchProgram,{#StringChange(MyAppName, '&', '&&')}}"; Verb: "runas"; Flags: nowait postinstall skipifsilent shellexec

[UninstallRun]
Filename: "netsh"; Parameters: "advfirewall firewall delete rule name=""SlimeDisplay Server"""; Flags: runhidden; RunOnceId: "RemoveFirewallRule"

[Code]
function IsVCRedistInstalled(): Boolean;
var
  Installed: Cardinal;
begin
  Result := RegQueryDWordValue(HKLM, 'SOFTWARE\Microsoft\VisualStudio\14.0\VC\Runtimes\x64', 'Installed', Installed) and (Installed = 1);
end;

procedure CurStepChanged(CurStep: TSetupStep);
var
  ErrorCode: Integer;
begin
  if (CurStep = ssPostInstall) and (not IsVCRedistInstalled()) then
  begin
    if MsgBox('Microsoft Visual C++ Redistributable (x64) is required to run SlimeDisplay. Open the download page now?', mbConfirmation, MB_YESNO) = IDYES then
    begin
      ShellExec('open', 'https://aka.ms/vs/17/release/vc_redist.x64.exe', '', '', SW_SHOW, ewNoWait, ErrorCode);
    end;
  end;
end;
