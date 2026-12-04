<#
.SYNOPSIS
  兜底/升级工具：一键把 MTT 搜索索引服务安装成 Windows 服务（开机自启、LocalSystem）。

.DESCRIPTION
  【定位说明】本脚本是兜底与服务更新工具，日常首选是在主程序界面里点
  「安装搜索服务」按钮（同样只需一次 UAC，效果相同）。只有在以下情况才需要本脚本：
    - 旧版本主程序（没有安装按钮）；
    - 服务已装好、需要升级/覆盖新版本的服务 exe；
    - 无法进图形界面时的命令行/远程安装。

  适用场景：便携式使用（把 mtt-file-manager.exe、mtt-search-service.exe 直接拷到
  任意电脑），不使用 setup 安装包。

  【使用前提】推荐目录布局（三者同目录）：
      某个文件夹\
        ├─ mtt-file-manager.exe        （主程序，及其运行所需 dll 等文件）
        ├─ mtt-search-service.exe      （服务程序，安装来源；纯静态链接、无 dll 依赖）
        └─ Install-mtt-search-service.ps1（本脚本）
    满足此布局时，直接右键本脚本运行即可，脚本一切路径均相对自身解析、
    不依赖任何开发环境；主 exe 和 dll 只是同目录存放，安装过程只使用服务 exe。
    （本脚本也可以单独和服务 exe 放在一起，主程序放别处同样能安装。）

  脚本会：
    1. 自检并自动请求管理员权限（弹一次 UAC，点"是"即可）；
    2. 只接受 release 版服务 exe：target\debug 的 debug 版会被直接拒绝，
       （装 debug 版会覆盖正式服务、且无法通过安全校验）；
    3. 把 mtt-search-service.exe 复制到 %ProgramFiles%\MTT File Manager\
       （服务必须装在系统安全目录，装在 D:\ 某文件夹里会被安全策略拒绝）；
       注意：服务以后永远从 %ProgramFiles%\MTT File Manager\ 运行，
       便携目录里那份 exe 只是拷贝来源，删掉不影响已装的服务；
    4. 若旧服务正在运行，先停止并等待其真正 Stopped（服务 exe 运行中被锁定，
       不停就覆盖会失败），最多等 30 秒；
    5. 执行 mtt-search-service.exe install 注册服务（服务名 MTTFileManagerSearch，
       自动启动）；
       【重要】install 会清空 C:\ProgramData\MTT-File-Manager\ 下的全部旧索引
       （含 search_index.db 和各盘快照），装完后索引在后台自动重建，
       重建期间全局搜索等索引相关功能暂不可用，文件管理本身不受影响；
    6. 立即启动服务并显示运行状态。

  装好后的效果：主程序一启动就自动连上服务；「正在生成文件与文件夹初始索引...」
  只在真正建索引时出现（并带各盘实时进度）；服务未运行时会显示警告并提供安装按钮。

  服务升级步骤（用本脚本覆盖新版）：
    1. cargo build --release -p mtt-search-service   （或拿到新版 release exe）
    2. 右键"使用 PowerShell 运行"本脚本（会自动停服务→覆盖→重启）
       或：powershell -ExecutionPolicy Bypass -File .\Install-mtt-search-service.ps1

.HOW TO RUN（怎么执行）:
  方法一：文件管理器里右键本文件 → "使用 PowerShell 运行"，在 UAC 弹窗点"是"。
          开发测试时把本脚本拷进 target\release：检测到编译产物来源会询问
          是否原地注册（输入 Y 即开发模式安装，与同目录主程序构成兄弟目录）。
  方法二：管理员 PowerShell 里执行：
          powershell -ExecutionPolicy Bypass -File .\Install-mtt-search-service.ps1
          （相对路径按脚本所在目录解析，例如 -ExePath .\mtt-search-service.exe）
  可选参数：-ExePath "D:\某个目录\mtt-search-service.exe"
            （不指定时：优先取本脚本同目录的 mtt-search-service.exe；
              仅当脚本放在仓库根目录且同目录没有 exe 时才会兜底找 target\release 的产物）
            注意：只接受 release 版；debug 版（target\debug）会被拒绝安装。
  开发模式：-AllowUnsafeDevInstall
            供开发测试用：跳过复制到 Program Files，直接原地注册 target\release
            的服务 exe（设置上游逃生口 MTT_SEARCH_ALLOW_UNSAFE_SERVICE_INSTALL=1），
            使服务与同目录的主程序构成"兄弟目录"通过身份校验。
            注意：服务运行期间会锁住该 exe，重编服务前需先停服务；
            切勿在对外分发的机器上使用。

.EXAMPLE
  .\Install-mtt-search-service.ps1
  .\Install-mtt-search-service.ps1 -ExePath "D:\MyTools\mtt-search-service.exe"

.NOTES
  卸载服务：使用同目录的 Uninstall-mtt-search-service.ps1（自动停服务→卸载→验证），
  或管理员 PowerShell 手动执行
    & "$env:ProgramFiles\MTT File Manager\mtt-search-service.exe" uninstall
  （卸载后索引数据仍留在 C:\ProgramData\MTT-File-Manager\，可手动删除）
#>
param(
    [string]$ExePath = "",
    # 开发模式：服务直接注册到 target\release 的编译产物路径（不经 Program
    # Files），与同目录的主程序构成"兄弟目录"从而通过身份校验。仅限开发机
    # 自用——会在提权会话中设置 MTT_SEARCH_ALLOW_UNSAFE_SERVICE_INSTALL=1
    # 跳过上游的服务路径安全策略。
    [switch]$AllowUnsafeDevInstall
)

$ErrorActionPreference = "Stop"

# ---- 1. 自动提权（若当前不是管理员，用 UAC 重新启动自己）----
$isAdmin = ([Security.Principal.WindowsPrincipal][Security.Principal.WindowsIdentity]::GetCurrent()
).IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)
if (-not $isAdmin) {
    $argList = @("-NoProfile", "-ExecutionPolicy", "Bypass", "-File", $PSCommandPath)
    if ($ExePath -ne "") { $argList += @("-ExePath", $ExePath) }
    if ($AllowUnsafeDevInstall) { $argList += "-AllowUnsafeDevInstall" }
    Start-Process -FilePath "powershell.exe" -ArgumentList $argList -Verb RunAs
    exit
}

# ---- 2. 定位服务 exe（相对本脚本所在目录，与开发环境无关）----
$scriptDir = Split-Path -Parent $MyInvocation.MyCommand.Path
if ($ExePath -eq "") {
    # 首选：脚本同目录的 mtt-search-service.exe（便携分发场景：
    # 把本脚本和服务 exe 放同一文件夹拷给任何人都能用）
    $portableCandidate = Join-Path $scriptDir "mtt-search-service.exe"
    # 次选：仅在仓库根目录运行时才找编译产物（开发机自用）
    $releaseCandidate = Join-Path $scriptDir "target\release\mtt-search-service.exe"
    if (Test-Path $portableCandidate) {
        $ExePath = $portableCandidate
    } elseif (Test-Path $releaseCandidate) {
        $ExePath = $releaseCandidate
    } else {
        $ExePath = $portableCandidate
    }
}
if (-not (Test-Path $ExePath)) {
    # 相对路径解析：按脚本所在目录兜底（UAC 重启后进程 cwd 会变成 System32）
    $relativeCandidate = Join-Path $scriptDir $ExePath
    if (Test-Path $relativeCandidate) {
        $ExePath = $relativeCandidate
    }
}
if (-not (Test-Path $ExePath)) {
    Write-Host "[错误] 未找到服务程序: $ExePath" -ForegroundColor Red
    Write-Host "请把本脚本放在 mtt-search-service.exe 旁边（仓库内会自动找 target\release），或用 -ExePath 指定路径。"
    Read-Host "按回车键退出"
    exit 1
}
# 只允许安装 release 版：debug 版会被安全策略拒绝，且会覆盖正式版服务
if (($ExePath -replace '/', '\').ToLower().Contains("\target\debug\")) {
    Write-Host "[错误] 检测到 debug 版服务 exe（target\debug），已停止安装。" -ForegroundColor Red
    Write-Host "请先执行 cargo build --release -p mtt-search-service，再用本脚本安装 release 版。"
    Read-Host "按回车键退出"
    exit 1
}
# 检测到 target\release 来源但未显式给开发模式开关时，交互确认一次
# （右键"使用 PowerShell 运行"无法传参数，确认后等同 -AllowUnsafeDevInstall）
$isReleaseBuildPath = ($ExePath -replace '/', '\').ToLower().Contains("\target\release\")
if ($isReleaseBuildPath -and -not $AllowUnsafeDevInstall) {
    Write-Host "检测到安装来源是 target\release 的编译产物。" -ForegroundColor Yellow
    Write-Host "开发模式（原地注册该路径，跳过 Program Files 与安全策略）需要确认。"
    $answer = Read-Host "原地注册 target\release 版服务？输入 Y 确认，其它键走正式安装（复制到 Program Files）"
    if ($answer -ieq "y") { $AllowUnsafeDevInstall = $true }
}

# ---- 3. 注册服务：开发模式（原地注册）或正式模式（复制到 Program Files）----
$isDevInstall = $AllowUnsafeDevInstall -and (($ExePath -replace '/', '\').ToLower().Contains("\target\release\"))
$svc = Get-Service -Name MTTFileManagerSearch -ErrorAction SilentlyContinue
if (-not $isDevInstall) {
    # 正式模式：复制到 Program Files 并注册那份拷贝
    $installDir = Join-Path $env:ProgramFiles "MTT File Manager"
    $installedExe = Join-Path $installDir "mtt-search-service.exe"
    Write-Host "[1/4] 复制服务程序到 $installDir ..."
    New-Item -ItemType Directory -Force -Path $installDir | Out-Null
    # 若旧服务正在运行，先停止并等待真正停止（exe 被锁时覆盖会失败）
    if ($svc -and $svc.Status -ne "Stopped") {
        Write-Host "    正在停止运行中的旧服务 ..."
        Stop-Service -Name MTTFileManagerSearch -Force -ErrorAction SilentlyContinue
        try {
            $svc.WaitForStatus("Stopped", "00:00:30")
        } catch {
            Write-Host "[错误] 服务 30 秒内未能停止，无法覆盖安装。请手动重启后重试。" -ForegroundColor Red
            Read-Host "按回车键退出"
            exit 1
        }
    }
    Copy-Item $ExePath $installedExe -Force
    $installTarget = $installedExe
} else {
    # 开发模式：跳过复制，直接原地注册 target\release 的 exe。
    # 需要上游的显式逃生口环境变量，且必须先停掉旧服务（exe 运行中被锁，
    # 重编服务前也要先停服务或卸载）。
    if ($svc -and $svc.Status -ne "Stopped") {
        Write-Host "[1/4] 停止运行中的旧服务（开发模式原地覆盖） ..."
        Stop-Service -Name MTTFileManagerSearch -Force -ErrorAction SilentlyContinue
        try { $svc.WaitForStatus("Stopped", "00:00:30") } catch { }
    }
    $env:MTT_SEARCH_ALLOW_UNSAFE_SERVICE_INSTALL = "1"
    $installTarget = $ExePath
    Write-Host "[1/4] 开发模式：原地注册 $ExePath （已设置 ALLOW_UNSAFE_SERVICE_INSTALL=1）" -ForegroundColor Yellow
}

Write-Host "[2/4] 注册 Windows 服务（会清空旧索引并自动重建）..."
& $installTarget install

Write-Host "[3/4] 启动服务 ..."
sc.exe start MTTFileManagerSearch | Out-Null
Start-Sleep -Seconds 2

# ---- 4. 验证 ----
Write-Host "[4/4] 服务状态："
sc.exe query MTTFileManagerSearch
Write-Host ""
$state = (Get-Service -Name MTTFileManagerSearch -ErrorAction SilentlyContinue).Status
if ($state -eq "Running") {
    Write-Host "完成！服务已安装并正在运行，开机自启。" -ForegroundColor Green
    Write-Host "提示：旧索引已按安装安全策略清空，后台会自动重建（期间可正常使用）。"
    if ($isDevInstall) {
        Write-Host ""
        Write-Host "【开发模式提醒】" -ForegroundColor Yellow
        Write-Host "  - 服务运行的是 target\release\mtt-search-service.exe，与主程序同目录（兄弟校验通过）；"
        Write-Host "  - 服务运行期间会锁定该 exe：重编服务前请先停止服务（sc.exe stop MTTFileManagerSearch）；"
        Write-Host "  - 此模式跳过了上游的服务路径安全策略，切勿在对外分发的机器上使用；"
        Write-Host "  - 换回正式安装：重跑本脚本（不带 -AllowUnsafeDevInstall）。"
    }
} else {
    Write-Host "服务已注册但未显示 Running，请稍后用 'sc.exe query MTTFileManagerSearch' 再查，" -ForegroundColor Yellow
    Write-Host "或把上面的输出反馈给开发者。"
}
Read-Host "按回车键关闭窗口"
