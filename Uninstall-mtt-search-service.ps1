<#
.SYNOPSIS
  备用工具：卸载 MTT 搜索索引服务（MTTFileManagerSearch）。

.DESCRIPTION
  与 Install-mtt-search-service.ps1 配对使用，用于测试重装、换目录重装或彻底移除。

  脚本会：
    1. 自动请求管理员权限（弹一次 UAC）；
    2. 停止运行中的服务并等待其真正 Stopped（最多 30 秒）；
       若 30 秒仍未停止（极少数卡死情况），按服务注册路径（PathName，
       旧布局回退 Program Files 路径）强制结束服务进程后再继续；
    3. 卸载：Program Files 旧安装优先用服务自带 uninstall；便携布局
       （原地注册）用 sc.exe delete——与服务自带 uninstall 等价
       （stop → delete），对任何注册路径都有效；
    4. 验证服务已从 SCM 消失；
       若遇到"标记为删除"（1072），提示重启一次电脑即可（不用重装系统——
       现代服务卸载失败基本只有这一种形态，重启后 SCM 清理完毕即可重新安装）；
    5. 默认【保留】索引数据：便携布局 = 服务 exe 同目录的 data\
       （旧安装回退 C:\ProgramData\MTT-File-Manager\，下次重装虽然
       install 会清空重建，但保留文件便于排查）；
       加 -PurgeData 参数才会在卸载成功后删除全部索引数据。

.HOW TO RUN（怎么执行）:
  方法一：右键本文件 → "使用 PowerShell 运行"，UAC 弹窗点"是"。
  方法二：管理员 PowerShell 执行：
          powershell -ExecutionPolicy Bypass -File .\Uninstall-mtt-search-service.ps1
  可选参数：
    -PurgeData   卸载成功后一并删除索引数据目录（便携布局为服务 exe
                 同目录的 data\，旧安装为 C:\ProgramData\MTT-File-Manager\）

.EXAMPLE
  .\Uninstall-mtt-search-service.ps1
  .\Uninstall-mtt-search-service.ps1 -PurgeData

.NOTES
  卸载后重装：把新的 mtt-search-service.exe 与本目录的 Install-mtt-search-service.ps1
  放在一起，右键运行即可。若提示"标记为删除"，重启电脑后再安装。
#>
param(
    [switch]$PurgeData
)

$ErrorActionPreference = "Stop"
$serviceName = "MTTFileManagerSearch"

# ---- 1. 自动提权 ----
$isAdmin = ([Security.Principal.WindowsPrincipal][Security.Principal.WindowsIdentity]::GetCurrent()
).IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)
if (-not $isAdmin) {
    $argList = @("-NoProfile", "-ExecutionPolicy", "Bypass", "-File", $PSCommandPath)
    if ($PurgeData) { $argList += "-PurgeData" }
    Start-Process -FilePath "powershell.exe" -ArgumentList $argList -Verb RunAs
    exit
}

# ---- 2. 停止服务并确保真正停止 ----
$svc = Get-Service -Name $serviceName -ErrorAction SilentlyContinue
if (-not $svc) {
    Write-Host "服务 $serviceName 本来就不存在，无需卸载。" -ForegroundColor Yellow
    Read-Host "按回车键关闭窗口"
    exit 0
}

# 提前取服务 exe 路径：第 5 步 -PurgeData 定位数据目录依赖它；
# sc delete 之后 Win32_Service 里查不到，所以必须在删除前获取。
$cimSvc = Get-CimInstance Win32_Service -Filter "Name='MTTFileManagerSearch'" -ErrorAction SilentlyContinue
$svcPath = if ($cimSvc -and $cimSvc.PathName) {
    ($cimSvc.PathName -replace '^"', '' -replace '"$', '')
} else {
    $null
}

if ($svc.Status -ne "Stopped") {
    Write-Host "[1/4] 停止运行中的服务 ..."
    Stop-Service -Name $serviceName -Force -ErrorAction SilentlyContinue
    try {
        $svc.WaitForStatus("Stopped", "00:00:30")
    } catch {
        Write-Host "    服务 30 秒未停止，尝试强制结束服务进程 ..."
        if ($svcPath) {
            Get-Process mtt-search-service -ErrorAction SilentlyContinue |
                Where-Object { $_.Path -eq $svcPath } |
                Stop-Process -Force -ErrorAction SilentlyContinue
        } else {
            # PathName 不可用时回退：旧安装（Program Files）布局路径。
            $exe = Join-Path $env:ProgramFiles "MTT File Manager\mtt-search-service.exe"
            Get-Process mtt-search-service -ErrorAction SilentlyContinue |
                Where-Object { $_.Path -eq $exe } |
                Stop-Process -Force -ErrorAction SilentlyContinue
        }
        try { $svc.WaitForStatus("Stopped", "00:00:15") } catch { }
    }
} else {
    Write-Host "[1/4] 服务已是停止状态。"
}

# ---- 3. 卸载（优先服务自带命令，兜底 sc delete）----
# 便携布局（原地注册）没有 Program Files 副本：直接用 sc.exe delete，
# 与服务自带 uninstall 等价（stop → delete）。
Write-Host "[2/4] 卸载服务 ..."
$installedExe = Join-Path $env:ProgramFiles "MTT File Manager\mtt-search-service.exe"
if (Test-Path $installedExe) {
    & $installedExe uninstall
} else {
    # Program Files 里的服务程序不存在（便携原地注册 / 已手动删除）：
    # sc.exe delete 对任何注册路径都有效。
    Write-Host "    未找到 Program Files 里的服务程序，直接用 sc.exe delete ..."
    sc.exe delete $serviceName | Out-Null
}

# ---- 4. 验证 ----
Write-Host "[3/4] 验证卸载结果 ..."
Start-Sleep -Seconds 2
$query = (sc.exe query $serviceName | Out-String)
if ($query -match "STATE\s*:\s*\d+\s+STOPPED") {
    Write-Host "[4/4] 服务已停止，但仍注册在案，执行 sc.exe delete ..."
    sc.exe delete $serviceName | Out-Null
    Start-Sleep -Seconds 2
    $query = (sc.exe query $serviceName | Out-String)
}

if ($query -match "标记为删除|MARKED_FOR_DELETE|marked for deletion") {
    Write-Host "[警告] 服务处于『标记为删除』状态：重启一次电脑即彻底消失，" -ForegroundColor Yellow
    Write-Host "之后可直接重新安装（无需重装系统——这是现代 Windows 服务卸载唯一常见的残留形态）。"
} elseif (-not (Get-Service -Name $serviceName -ErrorAction SilentlyContinue)) {
    Write-Host "卸载完成！服务已从系统中移除。" -ForegroundColor Green
} else {
    Write-Host "[警告] 服务仍在，请把以上输出反馈给开发者。" -ForegroundColor Red
}

# ---- 5. 可选：清理索引数据 ----
# 便携布局：数据目录 = 服务 exe 同目录的 data\；老安装 = C:\ProgramData\MTT-File-Manager。
# R18：数据目录规则的定义在服务端 crates/mtt-search-service/src/index_db/mod.rs；
# Install 脚本引用同一规则；installer/setup.iss 为安装包硬编码了
# ProgramData 路径（旧布局）。
# $svcPath 已在第 2 步提前取得（delete 之后 Win32_Service 查不到）。
$dataDir = $null
if ($svcPath) {
    $dataDir = Join-Path (Split-Path -Parent $svcPath) "data"
    if (-not (Test-Path $dataDir)) {
        # exe 目录下没有 data\（如 Program Files 旧布局）：置空后探旧布局回退，
        # 否则会打印"保留在 <不存在的目录>"。
        $dataDir = $null
        $legacy = Join-Path $env:ProgramData "MTT-File-Manager"
        if (Test-Path $legacy) { $dataDir = $legacy }
    }
} elseif (Test-Path (Join-Path $env:ProgramData "MTT-File-Manager")) {
    $dataDir = Join-Path $env:ProgramData "MTT-File-Manager"
}
if ($PurgeData) {
    if ($dataDir -and (Test-Path $dataDir)) {
        Remove-Item $dataDir -Recurse -Force
        Write-Host "索引数据已删除：$dataDir"
    }
} else {
    if ($dataDir) {
        Write-Host "索引数据保留在 $dataDir（如需一并删除，请加 -PurgeData 参数重跑）。"
    }
}

Read-Host "按回车键关闭窗口"
