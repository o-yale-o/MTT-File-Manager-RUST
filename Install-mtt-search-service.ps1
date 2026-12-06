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
  任意电脑的任意目录），不使用 setup 安装包。

  【使用前提】推荐目录布局（三者同目录）：
      某个文件夹\
        ├─ mtt-file-manager.exe        （主程序，及其运行所需 dll 等文件）
        ├─ mtt-search-service.exe      （服务程序，安装来源；纯静态链接、无 dll 依赖）
        └─ Install-mtt-search-service.ps1（本脚本）
    满足此布局时，直接右键本脚本运行即可，脚本一切路径均相对自身解析、
    不依赖任何开发环境。服务会【原地注册】：SCM 里记录的就是本目录这份
    mtt-search-service.exe——Windows 服务只能存绝对路径，"便携"是靠以
    主程序所在目录为锚点实现的；同目录布局同时满足服务端的客户端身份
    校验（服务只信任与自己同目录的主程序）。移动/删除本目录会导致服务
    无法启动，重新右键安装一次即可恢复。

  脚本会：
    1. 自检并自动请求管理员权限（弹一次 UAC，点"是"即可）；
    2. 只接受 release 版服务 exe：target\debug 的 debug 版会被直接拒绝，
       （装 debug 版会覆盖正式服务、且无法通过安全校验）；
    3. 若旧服务正在运行，先停止并等待其真正 Stopped（服务 exe 运行中被锁定，
       不停就原地覆盖会失败），最多等 30 秒；
    4. 执行 mtt-search-service.exe install 原地注册服务（服务名
       MTTFileManagerSearch，自动启动）；索引数据目录 = 服务 exe 同目录
       的 data\ 子文件夹（跟随服务目录，见服务端 index_db/mod.rs）；
       【重要】install 会清空该数据目录下的全部旧索引
       （含 search_index.db 和各盘快照），装完后索引在后台自动重建，
       重建期间全局搜索等索引相关功能暂不可用，文件管理本身不受影响；
       【注意】便携目录不在系统 Program Files 白名单内，脚本会设置上游
       逃生口 MTT_SEARCH_ALLOW_UNSAFE_SERVICE_INSTALL=1 完成注册——
       这是便携模型的固有取舍（服务 exe 与数据目录用户可写）；
    5. 立即启动服务并显示运行状态。

  装好后的效果：主程序一启动就自动连上服务；「正在生成文件与文件夹初始索引...」
  只在真正建索引时出现（并带各盘实时进度）；服务未运行时会显示警告并提供安装按钮。

  服务升级步骤（用本脚本覆盖新版）：
    1. cargo build --release -p mtt-search-service   （或拿到新版 release exe）
    2. 右键"使用 PowerShell 运行"本脚本（会自动：停服务 → sc delete 旧注册
       → 原地 install 重建 → 启动；exe 被锁定时覆盖会失败，所以先停）
       或：powershell -ExecutionPolicy Bypass -File .\Install-mtt-search-service.ps1

.HOW TO RUN（怎么执行）:
  方法一：文件管理器里右键本文件 → "使用 PowerShell 运行"，在 UAC 弹窗点"是"。
  方法二：管理员 PowerShell 里执行：
          powershell -ExecutionPolicy Bypass -File .\Install-mtt-search-service.ps1
          （相对路径按脚本所在目录解析，例如 -ExePath .\mtt-search-service.exe）
  可选参数：-ExePath "D:\某个目录\mtt-search-service.exe"
            （不指定时：优先取本脚本同目录的 mtt-search-service.exe）
            注意：只接受 release 版；debug 版（target\debug）会被拒绝安装。

.EXAMPLE
  .\Install-mtt-search-service.ps1
  .\Install-mtt-search-service.ps1 -ExePath "D:\MyTools\mtt-search-service.exe"

.NOTES
  卸载服务：使用同目录的 Uninstall-mtt-search-service.ps1（自动停服务→卸载→验证），
  或管理员 PowerShell 手动执行
    & "<本目录>\mtt-search-service.exe" uninstall
  （卸载后索引数据保留在服务 exe 同目录的 data\ 子文件夹，可手动删除）
#>
param(
    [string]$ExePath = ""
)

$ErrorActionPreference = "Stop"

# R17：本脚本与 src/infrastructure/windows/search_service_install.rs 中
# 内嵌的 PowerShell 载荷是同一流程的两份实现（内嵌是为了让主程序侧的
# UAC 运行绕过 ExecutionPolicy）；改动安装流程时请两处同步。
# R18：索引数据目录规则（服务 exe 同目录 data\）的定义在服务端
# crates/mtt-search-service/src/index_db/mod.rs；Uninstall 脚本引用同一
# 规则；installer/setup.iss 为安装包硬编码了 ProgramData 路径（旧布局）。

# ---- 1. 自动提权（若当前不是管理员，用 UAC 重新启动自己）----
$isAdmin = ([Security.Principal.WindowsPrincipal][Security.Principal.WindowsIdentity]::GetCurrent()
).IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)
if (-not $isAdmin) {
    $argList = @("-NoProfile", "-ExecutionPolicy", "Bypass", "-File", $PSCommandPath)
    if ($ExePath -ne "") { $argList += @("-ExePath", $ExePath) }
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
# （R19：与 src/infrastructure/windows/search_service_install.rs 的
# is_debug_service_exe 守卫同源，两处保持一致）
if (($ExePath -replace '/', '\').ToLower().Contains("\target\debug\")) {
    Write-Host "[错误] 检测到 debug 版服务 exe（target\debug），已停止安装。" -ForegroundColor Red
    Write-Host "请先执行 cargo build --release -p mtt-search-service，再用本脚本安装 release 版。"
    Read-Host "按回车键退出"
    exit 1
}
# ---- 3. 原地注册：服务直接指向本目录（便携模式）----
# Windows 服务注册的是绝对路径；"便携"靠的是以主程序所在目录为锚点，
# 而非相对路径。同目录布局同时满足服务端的客户端身份校验（兄弟目录）。
# 需要上游逃生口环境变量（目录由用户自选，不在 Program Files 白名单内）。
$svc = Get-Service -Name MTTFileManagerSearch -ErrorAction SilentlyContinue
if ($svc -and $svc.Status -ne "Stopped") {
    Write-Host "[1/4] 停止运行中的旧服务（exe 运行中被锁，原地覆盖前必须先停） ..."
    Stop-Service -Name MTTFileManagerSearch -Force -ErrorAction SilentlyContinue
    try {
        $svc.WaitForStatus("Stopped", "00:00:30")
    } catch {
        Write-Host "[错误] 服务 30 秒内未能停止，无法覆盖安装。请手动重启后重试。" -ForegroundColor Red
        Read-Host "按回车键退出"
        exit 1
    }
}
$env:MTT_SEARCH_ALLOW_UNSAFE_SERVICE_INSTALL = "1"
$installTarget = $ExePath
Write-Host "[2/4] 原地注册 $ExePath （会清空旧索引并自动重建）..."
# 已存在的旧注册必须先删（create 对已存在服务直接报 1073 放弃，
# 无法更新 binPath），删除后立刻重建。
sc.exe delete MTTFileManagerSearch | Out-Null
Start-Sleep -Seconds 2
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
    Write-Host ""
    Write-Host "【便携模式提醒】" -ForegroundColor Yellow
    Write-Host "  - 服务注册的就是本目录这份 mtt-search-service.exe（与主程序同目录，"
    Write-Host "    满足服务端的客户端身份校验）；移动/删除本目录会导致服务无法启动；"
    Write-Host "  - 服务运行期间会锁定该 exe：覆盖升级前请先停止服务（本脚本会自动处理）；"
    Write-Host "  - 此模式使用上游逃生口跳过了 Program Files 白名单（便携模型的固有取舍）；"
    Write-Host "  - 需要系统级加固布局请改用 setup 安装包。"
} else {
    Write-Host "服务已注册但未显示 Running，请稍后用 'sc.exe query MTTFileManagerSearch' 再查，" -ForegroundColor Yellow
    Write-Host "或把上面的输出反馈给开发者。"
}
Read-Host "按回车键关闭窗口"
