[CmdletBinding()]
param(
    [string]$TargetDirectory = $(if ($env:TOMATODESK_BUILD_CACHE) {
        $env:TOMATODESK_BUILD_CACHE
    }
    else {
        "D:\AbelTomato_Files\Developer\build-cache\tomatodesk"
    }),

    # 只输出解析后的路径，供其他脚本调用（不打印说明文字）。
    [switch]$Quiet
)

$ErrorActionPreference = "Stop"

$repositoryRoot = Split-Path -Parent $PSScriptRoot
$configDirectory = Join-Path $repositoryRoot ".cargo"
$configPath = Join-Path $configDirectory "config.toml"

# Cargo 在 Windows 上同样接受正斜杠，写进 TOML 不用转义反斜杠。
$normalizedTarget = $TargetDirectory.Replace("\", "/").TrimEnd("/")
if ([string]::IsNullOrWhiteSpace($normalizedTarget)) {
    throw "Build cache directory is empty."
}

New-Item -ItemType Directory -Force -Path $normalizedTarget | Out-Null
New-Item -ItemType Directory -Force -Path $configDirectory | Out-Null

# 这个文件写的是本机绝对路径，不能入库（CI 上没有 D: 盘），已加进 .gitignore。
$configText = @"
# 由 scripts/setup-build-cache.ps1 生成，不入库。
# 构建缓存统一放在仓库外，避免 C 盘 %TEMP% 被系统清理后缓存自坏。
[build]
target-dir = "$normalizedTarget"
"@

$utf8NoBom = [System.Text.UTF8Encoding]::new($false)
$existing = if (Test-Path -LiteralPath $configPath) {
    (Get-Content -Raw -LiteralPath $configPath).Replace("`r`n", "`n").TrimEnd("`n")
}
else {
    $null
}

if ($existing -ne $configText.TrimEnd("`n")) {
    [System.IO.File]::WriteAllText($configPath, $configText + "`n", $utf8NoBom)
    $written = $true
}
else {
    $written = $false
}

if ($Quiet) {
    Write-Output $normalizedTarget
    return
}

Write-Host "Build cache directory: $normalizedTarget"
Write-Host "Cargo config: $(if ($written) { 'updated' } else { 'unchanged' }) -> $configPath"
