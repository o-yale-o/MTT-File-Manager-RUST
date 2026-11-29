; ==========================================================================
; MTT File Manager - Inno Setup Script
; ==========================================================================
; Requires: Inno Setup 6+ (https://jrsoftware.org/isinfo.php)
; Build:    ISCC.exe installer\setup.iss
; ==========================================================================

#define MyAppName      "MTT File Manager"
#define MyAppVersion   "0.2.12"
#define MyAppPublisher "MTT"
#define MyAppExeName   "mtt-file-manager.exe"
#define MySearchSvc    "mtt-search-service.exe"
#define MySearchName   "MTTFileManagerSearch"
#define MyAppURL       "https://github.com/MTT-File-Manager-RUST"

; Source root is the repository root (one level above this .iss file)
#define SrcRoot        ".."
#ifndef BuildOutputDir
  #define BuildOutputDir AddBackslash(SourcePath) + SrcRoot + "\target\release"
#endif
#ifdef NoOnlineUpdates
  #define InstallerSuffix "-no-update"
#else
  #define InstallerSuffix ""
#endif
#define MyAppExeHash   GetSHA256OfFile(AddBackslash(BuildOutputDir) + MyAppExeName)

[Setup]
AppId={{E3A9F1B2-7C4D-4E5F-8A1B-2C3D4E5F6A7B}
AppName={#MyAppName}
AppVersion={#MyAppVersion}
AppPublisher={#MyAppPublisher}
AppPublisherURL={#MyAppURL}
AppSupportURL={#MyAppURL}
DefaultDirName={autopf}\{#MyAppName}
DefaultGroupName={#MyAppName}
AllowNoIcons=yes
; Output installer to installer\output\
OutputDir={#SrcRoot}\installer\output
OutputBaseFilename=MTT-File-Manager-Setup-{#MyAppVersion}{#InstallerSuffix}
SetupIconFile={#SrcRoot}\appicon.ico
UninstallDisplayIcon={app}\{#MyAppExeName}
Compression=lzma2/ultra64
; Non-solid packing kept Deep Instinct from flagging the 0.2.14 installer.
SolidCompression=no
LZMAUseSeparateProcess=yes
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
WizardStyle=modern
PrivilegesRequired=admin
MinVersion=10.0
DisableProgramGroupPage=yes
DisableDirPage=yes

[Languages]
Name: "english";    MessagesFile: "compiler:Default.isl"
Name: "portuguese";  MessagesFile: "compiler:Languages\BrazilianPortuguese.isl"
Name: "chinese";     MessagesFile: "languages\ChineseSimplified.isl"
Name: "russian";     MessagesFile: "languages\Russian.isl"
Name: "greek";       MessagesFile: "languages\Greek.isl"

[Tasks]
Name: "desktopicon";  Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked

[InstallDelete]
; Remove the retired integrated updater from older installations.
Type: files; Name: "{app}\mtt-updater.exe"
; Remove obsolete modern-menu artifacts from older installations.
Type: files; Name: "{app}\mtt_explorer_command.dll"
Type: files; Name: "{app}\mtt-file-manager.identity.msix"
Type: files; Name: "{app}\unregister_sparse_package.ps1"

[Files]
; Main executable
Source: "{#BuildOutputDir}\{#MyAppExeName}"; DestDir: "{app}"; Flags: ignoreversion

; License and notice files
Source: "{#SrcRoot}\LICENSE"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#SrcRoot}\NOTICE"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#SrcRoot}\THIRD_PARTY_NOTICES.md"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#SrcRoot}\third_party_licenses\*"; DestDir: "{app}\third_party_licenses"; Flags: ignoreversion recursesubdirs

; libmpv runtime
Source: "{#BuildOutputDir}\libmpv-2.dll"; DestDir: "{app}"; Flags: ignoreversion

; Pdfium runtime
Source: "{#BuildOutputDir}\pdfium.dll"; DestDir: "{app}"; Flags: ignoreversion

; Search service
Source: "{#BuildOutputDir}\{#MySearchSvc}"; DestDir: "{app}"; Flags: ignoreversion

; Restore the current folder integration and clean up legacy context-menu entries.
Source: "{#SrcRoot}\installer\cleanup_context_menu.ps1"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#SrcRoot}\installer\restore_folder_integration.ps1"; DestDir: "{app}"; Flags: ignoreversion

; mpv portable config (scripts, settings)
Source: "{#SrcRoot}\mpv_ui\portable_config\mpv.conf";            DestDir: "{app}\mpv_ui\portable_config"; Flags: ignoreversion
Source: "{#SrcRoot}\mpv_ui\portable_config\input.conf";          DestDir: "{app}\mpv_ui\portable_config"; Flags: ignoreversion
Source: "{#SrcRoot}\mpv_ui\portable_config\scripts\autoload.lua"; DestDir: "{app}\mpv_ui\portable_config\scripts"; Flags: ignoreversion
Source: "{#SrcRoot}\mpv_ui\portable_config\scripts\modernH.lua";  DestDir: "{app}\mpv_ui\portable_config\scripts"; Flags: ignoreversion
Source: "{#SrcRoot}\mpv_ui\portable_config\scripts\vsr.lua";      DestDir: "{app}\mpv_ui\portable_config\scripts"; Flags: ignoreversion
Source: "{#SrcRoot}\mpv_ui\portable_config\script-opts\*";       DestDir: "{app}\mpv_ui\portable_config\script-opts"; Flags: ignoreversion recursesubdirs
Source: "{#SrcRoot}\mpv_ui\portable_config\fonts\*";              DestDir: "{app}\mpv_ui\portable_config\fonts"; Flags: ignoreversion recursesubdirs

[Icons]
Name: "{group}\{#MyAppName}";         Filename: "{app}\{#MyAppExeName}"; WorkingDir: "{app}"
Name: "{autodesktop}\{#MyAppName}";   Filename: "{app}\{#MyAppExeName}"; Tasks: desktopicon; WorkingDir: "{app}"

[Run]
; (Re)install and start the search indexer Windows service.
; The service was already stopped in CurStepChanged(ssInstall) before files
; were copied, so "install" here is idempotent for fresh installs and safe
; for upgrades.
Filename: "{app}\{#MySearchSvc}"; Parameters: "install"; StatusMsg: "{cm:InstallSearchService}"; Flags: runhidden waituntilterminated
Filename: "{sys}\sc.exe"; Parameters: "start {#MySearchName}"; StatusMsg: "{cm:StartSearchService}"; Flags: runhidden waituntilterminated

[UninstallRun]
; Older uninstall logs retain the removed MSIX command. The latest entry with
; this RunOnceId supersedes it without invoking any package or script cleanup.
Filename: "{sys}\cmd.exe"; Parameters: "/d /c exit /b 0"; RunOnceId: "UnregisterMttSparsePackage"; Flags: runhidden waituntilterminated
; Use the app's transactional restoration, including canonical Open backups,
; while the executable is still present. The guard prevents an accumulated entry
; from opening an older application's UI after an upgrade/downgrade.
Filename: "{sys}\WindowsPowerShell\v1.0\powershell.exe"; Parameters: "-NoProfile -NonInteractive -ExecutionPolicy Bypass -File ""{app}\restore_folder_integration.ps1"" -ApplicationPath ""{app}\{#MyAppExeName}"" -ExpectedSha256 ""{#MyAppExeHash}"""; RunOnceId: "RestoreMttFolderIntegration"; Flags: runhidden waituntilterminated
Filename: "{sys}\WindowsPowerShell\v1.0\powershell.exe"; Parameters: "-NoProfile -NonInteractive -ExecutionPolicy Bypass -File ""{app}\cleanup_context_menu.ps1"" -ApplicationPath ""{app}\{#MyAppExeName}"""; RunOnceId: "CleanupMttContextMenu"; Flags: runhidden waituntilterminated
; Stop and remove the search service before files are deleted
Filename: "{sys}\sc.exe"; Parameters: "stop {#MySearchName}"; RunOnceId: "StopSearchService"; Flags: runhidden waituntilterminated
Filename: "{app}\{#MySearchSvc}"; Parameters: "uninstall"; RunOnceId: "UninstallSearchService"; Flags: runhidden waituntilterminated

[Code]
#include "vcredist.iss"

const
  ProgramDataCacheDir = 'C:\ProgramData\MTT-File-Manager';
  DefaultFolderOpenCommandKey = 'Software\Classes\Folder\shell\open\command';
  DefaultFolderExploreCommandKey = 'Software\Classes\Folder\shell\explore\command';
  ExplorerDelegateExecute = '{11dbb47c-a525-400b-9e80-a54615a090c0}';

function MTTFolderCommand: String;
begin
  Result := '"' + ExpandConstant('{app}\{#MyAppExeName}') + '" --open-folder "%1"';
end;

function MTTWinECommand: String;
begin
  Result := '"' + ExpandConstant('{app}\{#MyAppExeName}') + '"';
end;

#include "win_e_restore.iss"

procedure RestoreExplorerDefaultManagerIfOwned;
var
  CurrentCommand: String;
begin
  if RegQueryStringValue(HKCU, DefaultFolderOpenCommandKey, '', CurrentCommand) and
    (CompareText(CurrentCommand, MTTFolderCommand) = 0) then
  begin
    RegWriteStringValue(HKCU, 'Software\Classes\Folder\shell\open',
      'MultiSelectModel', 'Document');
    RegWriteExpandStringValue(HKCU, DefaultFolderOpenCommandKey, '',
      '%SystemRoot%\Explorer.exe');
    RegWriteStringValue(HKCU, DefaultFolderOpenCommandKey,
      'DelegateExecute', ExplorerDelegateExecute);
  end;

  if RegQueryStringValue(HKCU, DefaultFolderExploreCommandKey, '', CurrentCommand) and
    (CompareText(CurrentCommand, MTTFolderCommand) = 0) then
  begin
    RegWriteDWordValue(HKCU, 'Software\Classes\Folder\shell\explore',
      'LaunchExplorerFlags', $18);
    RegWriteStringValue(HKCU, 'Software\Classes\Folder\shell\explore',
      'MultiSelectModel', 'Document');
    RegWriteStringValue(HKCU, 'Software\Classes\Folder\shell\explore',
      'ProgrammaticAccessOnly', '');
    RegDeleteValue(HKCU, DefaultFolderExploreCommandKey, '');
    RegWriteStringValue(HKCU, DefaultFolderExploreCommandKey,
      'DelegateExecute', ExplorerDelegateExecute);
  end;

  if not RestoreWinEIfOwned then
    Log('Could not restore Win+E completely; remaining recovery data was retained.');
end;

function DeleteProgramDataCache: Boolean;
var
  Attempts: Integer;
begin
  Result := not DirExists(ProgramDataCacheDir);
  Attempts := 0;
  while (not Result) and (Attempts < 60) do
  begin
    Log('Deleting MTT ProgramData cache directory: ' + ProgramDataCacheDir);
    DelTree(ProgramDataCacheDir, True, True, True);
    Result := not DirExists(ProgramDataCacheDir);
    if not Result then
      Sleep(500);
    Attempts := Attempts + 1;
  end;

  if not Result then
    Log('Failed to delete MTT ProgramData cache directory after retries: ' + ProgramDataCacheDir);
end;

function IsSecureInstallDirectory: Boolean;
begin
  Result := CompareText(
    ExpandConstant('{app}'),
    ExpandConstant('{autopf}\{#MyAppName}')) = 0;
end;

function StartSearchServiceAfterFailedStop: Boolean;
var
  ResultCode: Integer;
  Attempts: Integer;
begin
  Result := False;
  Attempts := 0;
  while (not Result) and (Attempts < 60) do
  begin
    ResultCode := -1;
    if Exec(ExpandConstant('{sys}\sc.exe'), 'start {#MySearchName}', '', SW_HIDE,
      ewWaitUntilTerminated, ResultCode) and (ResultCode = 0) then
      Result := True
    else
      Sleep(500);
    Attempts := Attempts + 1;
  end;
end;

// Query the numeric ServiceControllerStatus through the trusted system
// PowerShell so setup does not depend on localized `sc query` output.
function IsSearchServiceStopped: Boolean;
var
  ResultCode: Integer;
begin
  ResultCode := -1;
  Result := Exec(
    ExpandConstant('{sys}\WindowsPowerShell\v1.0\powershell.exe'),
    '-NoProfile -NonInteractive -Command "$s=Get-Service -Name ''{#MySearchName}'' ' +
    '-ErrorAction SilentlyContinue; if ($null -eq $s -or [int]$s.Status -eq 1) ' +
    '{ exit 0 } else { exit 1 }"',
    '', SW_HIDE, ewWaitUntilTerminated, ResultCode) and (ResultCode = 0);
end;

function StopSearchServiceIfRunning(var WasRunning: Boolean): Boolean;
var
  ResultCode: Integer;
  Attempts: Integer;
begin
  WasRunning := not IsSearchServiceStopped;
  if not WasRunning then
  begin
    Result := True;
    Exit;
  end;

  ResultCode := -1;
  Exec(ExpandConstant('{sys}\sc.exe'), 'stop {#MySearchName}', '', SW_HIDE,
    ewWaitUntilTerminated, ResultCode);

  Result := False;
  Attempts := 0;
  while (not Result) and (Attempts < 60) do
  begin
    Result := IsSearchServiceStopped;
    if not Result then
      Sleep(500);
    Attempts := Attempts + 1;
  end;
end;

// Before Inno Setup copies any files, stop the running service so that:
//   1. The .exe is not locked and can be replaced.
//   2. The service cannot be killed mid-write leaving .bin.tmp on disk.
// The search index cache is retained across upgrades.
procedure CurStepChanged(CurStep: TSetupStep);
var
  ServiceWasRunning: Boolean;
begin
  if CurStep = ssInstall then
  begin
    if not IsSecureInstallDirectory then
      RaiseException(CustomMessage('SecureInstallDirectoryError'));

    if not StopSearchServiceIfRunning(ServiceWasRunning) then
    begin
      if ServiceWasRunning then
        StartSearchServiceAfterFailedStop;
      RaiseException(CustomMessage('SearchServiceStopTimeout'));
    end;
  end;

  // Persist the language selected during installation so the app can
  // start in the same language on first launch. The app reads this key
  // from HKLM (read-only, no admin required) and persists it to SQLite.
  // Cleanup happens in CurUninstallStepChanged.
  if CurStep = ssPostInstall then
  begin
    if ActiveLanguage = 'english' then
      RegWriteStringValue(HKLM, 'SOFTWARE\MTT-File-Manager', 'InstallerLanguage', 'en')
    else if ActiveLanguage = 'portuguese' then
      RegWriteStringValue(HKLM, 'SOFTWARE\MTT-File-Manager', 'InstallerLanguage', 'pt-BR')
    else if ActiveLanguage = 'chinese' then
      RegWriteStringValue(HKLM, 'SOFTWARE\MTT-File-Manager', 'InstallerLanguage', 'zh-CN')
    else if ActiveLanguage = 'russian' then
      RegWriteStringValue(HKLM, 'SOFTWARE\MTT-File-Manager', 'InstallerLanguage', 'ru')
    else if ActiveLanguage = 'greek' then
      RegWriteStringValue(HKLM, 'SOFTWARE\MTT-File-Manager', 'InstallerLanguage', 'el');
    RegWriteStringValue(HKLM, 'SOFTWARE\MTT-File-Manager', 'InstallGeneration',
      GetDateTimeString('yyyy-mm-dd hh:nn:ss.zzz', '-', ':'));
  end;
end;

procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
begin
  if CurUninstallStep = usUninstall then
    RestoreExplorerDefaultManagerIfOwned;

  if CurUninstallStep = usPostUninstall then
  begin
    if not DeleteProgramDataCache then
      Log('Search index cache could not be fully removed during uninstall.');
    RegDeleteValue(HKLM, 'SOFTWARE\MTT-File-Manager', 'InstallerLanguage');
    RegDeleteKeyIncludingSubkeys(HKLM, 'SOFTWARE\MTT-File-Manager');
  end;
end;

[CustomMessages]
#include "vcredist_messages.iss"
english.InstallSearchService=Installing search service...
english.StartSearchService=Starting search service...
english.SecureInstallDirectoryError=MTT File Manager must be installed in its protected Program Files directory.
english.SearchServiceStopTimeout=The search service did not stop within 30 seconds. Setup was stopped before updating any files.

portuguese.InstallSearchService=Instalando o servi莽o de busca...
portuguese.StartSearchService=Iniciando o servi莽o de busca...
portuguese.SecureInstallDirectoryError=O MTT File Manager deve ser instalado na pasta protegida Arquivos de Programas.
portuguese.SearchServiceStopTimeout=O servi莽o de busca n茫o foi interrompido em 30 segundos. A instala莽茫o foi interrompida antes da atualiza莽茫o dos arquivos.

chinese.InstallSearchService=姝ｅ湪瀹夎鎼滅储鏈嶅姟...
chinese.StartSearchService=姝ｅ湪鍚姩鎼滅储鏈嶅姟...
chinese.SecureInstallDirectoryError=MTT File Manager 蹇呴』瀹夎鍦ㄥ彈淇濇姢鐨勨€滅▼搴忔枃浠垛€濈洰褰曚腑銆?
chinese.SearchServiceStopTimeout=鎼滅储鏈嶅姟鏈兘鍦?30 绉掑唴鍋滄銆傚畨瑁呯▼搴忓凡鍋滄锛屽皻鏈洿鏂颁换浣曟枃浠躲€?

russian.InstallSearchService=校褋褌邪薪芯胁泻邪 褋谢褍卸斜褘 锌芯懈褋泻邪...
russian.StartSearchService=袟邪锌褍褋泻 褋谢褍卸斜褘 锌芯懈褋泻邪...
russian.SecureInstallDirectoryError=MTT File Manager 薪械芯斜褏芯写懈屑芯 褍褋褌邪薪芯胁懈褌褜 胁 蟹邪褖懈褖褢薪薪褍褞 锌邪锌泻褍 Program Files.
russian.SearchServiceStopTimeout=小谢褍卸斜邪 锌芯懈褋泻邪 薪械 芯褋褌邪薪芯胁懈谢邪褋褜 蟹邪 30 褋械泻褍薪写. 校褋褌邪薪芯胁泻邪 锌褉械褉胁邪薪邪 写芯 芯斜薪芯胁谢械薪懈褟 褎邪泄谢芯胁.

greek.InstallSearchService=螘纬魏伪蟿维蟽蟿伪蟽畏 蟿畏蟼 蠀蟺畏蟻蔚蟽委伪蟼 伪谓伪味萎蟿畏蟽畏蟼...
greek.StartSearchService=螘魏魏委谓畏蟽畏 蟿畏蟼 蠀蟺畏蟻蔚蟽委伪蟼 伪谓伪味萎蟿畏蟽畏蟼...
greek.SecureInstallDirectoryError=韦慰 MTT File Manager 蟺蟻苇蟺蔚喂 谓伪 蔚纬魏伪蟿伪蟽蟿伪胃蔚委 蟽蟿慰谓 蟺蟻慰蟽蟿伪蟿蔚蠀渭苇谓慰 魏伪蟿维位慰纬慰 Program Files.
greek.SearchServiceStopTimeout=螚 蠀蟺畏蟻蔚蟽委伪 伪谓伪味萎蟿畏蟽畏蟼 未蔚谓 蟽蟿伪渭维蟿畏蟽蔚 蔚谓蟿蠈蟼 30 未蔚蠀蟿蔚蟻慰位苇蟺蟿蠅谓. 螚 蔚纬魏伪蟿维蟽蟿伪蟽畏 未喂伪魏蠈蟺畏魏蔚 蟺蟻喂谓 蔚谓畏渭蔚蟻蠅胃慰蠉谓 伪蟻蠂蔚委伪.
