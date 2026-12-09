[CmdletBinding()]
param(
    [Parameter(Position = 0)]
    [ValidateSet("check", "build", "clippy", "test", "fmt")]
    [string]$Command = "check",

    [Parameter(Position = 1, ValueFromRemainingArguments = $true)]
    [string[]]$CargoArgs
)

$ErrorActionPreference = "Stop"

$repositoryRoot = Split-Path -Parent $PSScriptRoot
$manifestPath = Join-Path $repositoryRoot "src-tauri\Cargo.toml"

# 构建缓存统一在仓库外（见 docs/development.md「构建缓存布局」）。这里显式设置
# CARGO_TARGET_DIR，与 .cargo/config.toml 的 target-dir 指向同一路径：即使某个
# 工具不读 config，落点也一致，不会产生第二份缓存。
$targetDirectory = & (Join-Path $PSScriptRoot "setup-build-cache.ps1") -Quiet
if ([string]::IsNullOrWhiteSpace($targetDirectory)) {
    throw "Unable to resolve the build cache directory."
}

New-Item -ItemType Directory -Force -Path $targetDirectory | Out-Null
$env:CARGO_TARGET_DIR = $targetDirectory
$env:CARGO_INCREMENTAL = "0"

Write-Host "Using Windows Cargo: $(Get-Command cargo | Select-Object -ExpandProperty Source)"
Write-Host "Cargo target directory: $targetDirectory"

& cargo $Command --manifest-path $manifestPath @CargoArgs
if ($LASTEXITCODE -ne 0) {
    exit $LASTEXITCODE
}
