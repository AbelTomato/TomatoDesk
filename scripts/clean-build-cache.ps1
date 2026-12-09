[CmdletBinding(SupportsShouldProcess = $true)]
param(
    # 清掉非主目录：src-tauri\target、artifacts\cargo-target、%TEMP%\TomatoDesk\cargo-*
    [switch]$Purge,

    # 清掉主缓存目录（等价 cargo clean，下次全量重编）
    [switch]$Reset,

    # 有构建进程在跑时也照删（默认会拒绝）
    [switch]$Force
)

$ErrorActionPreference = "Stop"

$repositoryRoot = Split-Path -Parent $PSScriptRoot
$primaryTarget = & (Join-Path $PSScriptRoot "setup-build-cache.ps1") -Quiet
if ([string]::IsNullOrWhiteSpace($primaryTarget)) {
    throw "Unable to resolve the build cache directory."
}

# 白名单式枚举：只认这几个位置，不扫描整盘。
# %TEMP%\TomatoDesk 下的日志与 t*-backup 是用户数据，不在名单内，永远不碰。
$legacyTargets = [System.Collections.Generic.List[string]]::new()
$legacyTargets.Add((Join-Path $repositoryRoot "src-tauri\target"))
$legacyTargets.Add((Join-Path $repositoryRoot "artifacts\cargo-target"))

$tempRoot = Join-Path $env:TEMP "TomatoDesk"
if (Test-Path -LiteralPath $tempRoot) {
    Get-ChildItem -LiteralPath $tempRoot -Directory -Filter "cargo-*" -ErrorAction SilentlyContinue |
        ForEach-Object { $legacyTargets.Add($_.FullName) }
}

function Get-DirectoryBytes([string]$Path) {
    if (-not (Test-Path -LiteralPath $Path)) { return $null }
    $sum = (Get-ChildItem -LiteralPath $Path -Recurse -File -Force -ErrorAction SilentlyContinue |
            Measure-Object -Property Length -Sum).Sum
    if ($null -eq $sum) { return [int64]0 }
    return [int64]$sum
}

function Format-Gigabytes($Bytes) {
    if ($null -eq $Bytes) { return "-" }
    return ("{0:N1} GB" -f ($Bytes / 1GB))
}

function Remove-CacheDirectory([string]$Path) {
    if (-not (Test-Path -LiteralPath $Path)) { return }
    # 构建缓存动辄数十 GB，走回收站既慢又占盘；这里直接删除。
    # 整目录删除遇到瞬时占用（杀软扫描、索引器）会整体中断，因此失败后重试，
    # 仍失败则退回逐文件删除：慢一些，但不会因为一个文件卡住整批。
    for ($attempt = 1; $attempt -le 3; $attempt++) {
        try {
            [System.IO.Directory]::Delete($Path, $true)
            return
        }
        catch {
            if ($attempt -eq 3) {
                Remove-FilesBestEffort $Path
                return
            }
            Start-Sleep -Seconds 2
        }
    }
}

function Remove-FilesBestEffort([string]$Path) {
    $files = Get-ChildItem -LiteralPath $Path -Recurse -File -Force -ErrorAction SilentlyContinue
    foreach ($file in $files) {
        for ($attempt = 0; $attempt -lt 3; $attempt++) {
            try { [System.IO.File]::Delete($file.FullName); break }
            catch { Start-Sleep -Milliseconds 200 }
        }
    }
    $directories = Get-ChildItem -LiteralPath $Path -Recurse -Directory -Force -ErrorAction SilentlyContinue |
        Sort-Object { $_.FullName.Length } -Descending
    foreach ($directory in $directories) {
        try { [System.IO.Directory]::Delete($directory.FullName, $false) } catch { }
    }
    try { [System.IO.Directory]::Delete($Path, $false) } catch { }
}

$entries = [System.Collections.Generic.List[object]]::new()
$entries.Add([pscustomobject]@{
        Kind  = "primary"
        Path  = $primaryTarget
        Bytes = Get-DirectoryBytes $primaryTarget
    })
foreach ($path in $legacyTargets) {
    $entries.Add([pscustomobject]@{
            Kind  = "legacy"
            Path  = $path
            Bytes = Get-DirectoryBytes $path
        })
}

Write-Host "Rust build cache"
Write-Host ""
foreach ($entry in $entries) {
    $state = if ($null -eq $entry.Bytes) { "missing" } else { Format-Gigabytes $entry.Bytes }
    Write-Host ("  {0,-8} {1,10}  {2}" -f $entry.Kind, $state, $entry.Path)
}
Write-Host ""

if (-not $Purge -and -not $Reset) {
    Write-Host "只读报告，未删除任何内容。"
    Write-Host "  -Purge  清掉上面标 legacy 的目录"
    Write-Host "  -Reset  清掉 primary（下次全量重编）"
    return
}

$busy = Get-Process -Name cargo, rustc, tomatodesk -ErrorAction SilentlyContinue
if ($busy -and -not $Force) {
    $names = ($busy | Select-Object -ExpandProperty ProcessName -Unique) -join ", "
    throw "构建进程仍在运行（$names）。先结束它们，或加 -Force。"
}

if ($Purge) {
    foreach ($entry in $entries | Where-Object { $_.Kind -eq "legacy" -and $null -ne $_.Bytes }) {
        if ($PSCmdlet.ShouldProcess($entry.Path, "Remove legacy build cache")) {
            Remove-CacheDirectory $entry.Path
            Write-Host "removed  $($entry.Path)"
        }
    }
}

if ($Reset) {
    if ($PSCmdlet.ShouldProcess($primaryTarget, "Remove primary build cache")) {
        Remove-CacheDirectory $primaryTarget
        Write-Host "removed  $primaryTarget"
    }
}
