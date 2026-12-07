[CmdletBinding()]
param(
    [string]$RouterSource,
    [string]$AgentSource
)

$ErrorActionPreference = "Stop"

$repositoryRoot = Split-Path -Parent $PSScriptRoot
$destination = Join-Path $repositoryRoot "src-tauri\binaries"
$destinationRouter = Join-Path $destination "tomato-router.exe"
$destinationAgent = Join-Path $destination "tomato-agent"

function Resolve-Source {
    param(
        [string]$Explicit,
        [string]$EnvironmentName,
        [string[]]$Fallbacks,
        [string]$Label
    )

    if (-not [string]::IsNullOrWhiteSpace($Explicit)) {
        return $Explicit
    }
    $fromEnvironment = [Environment]::GetEnvironmentVariable($EnvironmentName)
    if (-not [string]::IsNullOrWhiteSpace($fromEnvironment)) {
        return $fromEnvironment
    }
    foreach ($fallback in $Fallbacks) {
        if (Test-Path -LiteralPath $fallback) {
            return $fallback
        }
    }
    throw "$Label 产物不存在。先构建它，或用参数 / $EnvironmentName 指定路径。尝试过：$($Fallbacks -join '、')"
}

# 源路径解析顺序：显式参数 → 环境变量 → 兄弟仓库默认位置。
# Router 的 Cargo 包名在 2026-12-02 改成 tomato_router，产物随之变成 tomato_router.exe；
# 旧构建与已发布的安装包里仍是 tomato-router.exe，两个名字都要认，装到安装包里的
# 目标名固定保持 tomato-router.exe（Desk 的 resolve_binary 与 Codex 配置都按它找）。
$routerSourcePath = Resolve-Source -Explicit $RouterSource -EnvironmentName "TOMATODESK_ROUTER_SRC" `
    -Fallbacks @(
        (Join-Path $repositoryRoot "..\TomatoRouter\target\release\tomato_router.exe"),
        (Join-Path $repositoryRoot "..\TomatoRouter\target\release\tomato-router.exe")
    ) -Label "RouterSource"
$agentSourcePath = Resolve-Source -Explicit $AgentSource -EnvironmentName "TOMATODESK_AGENT_SRC" `
    -Fallbacks @((Join-Path $repositoryRoot "..\TomatoAgent\backend\dist\tomato-agent")) -Label "AgentSource"

if (-not (Test-Path -LiteralPath $routerSourcePath -PathType Leaf)) {
    throw "Router 产物不是文件：$routerSourcePath"
}
$agentExecutable = Join-Path $agentSourcePath "tomato-agent.exe"
if (-not (Test-Path -LiteralPath $agentExecutable -PathType Leaf)) {
    throw "TomatoAgent 产物目录里没有 tomato-agent.exe：$agentSourcePath（onedir 必须是整个 dist\tomato-agent 目录，不是单个 exe）"
}

New-Item -ItemType Directory -Force -Path $destination | Out-Null

Copy-Item -LiteralPath $routerSourcePath -Destination $destinationRouter -Force

# onedir 有数百个文件，robocopy /MIR 比 Copy-Item -Recurse 快一个数量级，
# 并且会清掉上一轮残留（PyInstaller 换依赖后旧 pyd 会留在目录里）。
$robocopyOutput = & robocopy $agentSourcePath $destinationAgent /MIR /NFL /NDL /NJH /NJS /NP
$robocopyExit = $LASTEXITCODE
if ($robocopyExit -ge 8) {
    throw "复制 TomatoAgent 产物失败（robocopy 退出码 $robocopyExit）：$($robocopyOutput -join "`n")"
}
$global:LASTEXITCODE = 0

function Get-BinaryVersion {
    param([string]$Executable, [string[]]$Arguments)

    try {
        $output = & $Executable @Arguments 2>&1
        if ($LASTEXITCODE -eq 0 -and $output) {
            return ($output | Select-Object -First 1).ToString().Trim()
        }
    }
    catch {
        # 版本打印失败不影响打包，只影响日志可读性。
    }
    return "unknown"
}

$routerVersion = Get-BinaryVersion -Executable $destinationRouter -Arguments @("--version")
$agentVersion = Get-BinaryVersion -Executable (Join-Path $destinationAgent "tomato-agent.exe") -Arguments @("version")

$routerHash = (Get-FileHash -LiteralPath $destinationRouter -Algorithm SHA256).Hash.ToLowerInvariant()
$agentFiles = @(Get-ChildItem -LiteralPath $destinationAgent -Recurse -File)
$agentBytes = ($agentFiles | Measure-Object -Property Length -Sum).Sum
$agentSizeMb = [math]::Round($agentBytes / 1MB, 2)

Write-Host "Router : $routerVersion  ($([math]::Round((Get-Item $destinationRouter).Length / 1MB, 2)) MB)"
Write-Host "         sha256 $routerHash"
Write-Host "Agent  : $agentVersion  ($agentSizeMb MB, $($agentFiles.Count) files)"
Write-Host "Staged : $destination"

# 写一份清单，打包后核对安装内容与这里声明的是同一份产物。
$manifest = [ordered]@{
    stagedAtUtc = [DateTime]::UtcNow.ToString("o")
    router = [ordered]@{
        version = $routerVersion
        sha256 = $routerHash
        source = (Resolve-Path -LiteralPath $routerSourcePath).Path
    }
    agent = [ordered]@{
        version = $agentVersion
        files = $agentFiles.Count
        sizeMb = $agentSizeMb
        source = (Resolve-Path -LiteralPath $agentSourcePath).Path
    }
}
$manifestPath = Join-Path $destination "staged.json"
$utf8NoBom = [System.Text.UTF8Encoding]::new($false)
[System.IO.File]::WriteAllText($manifestPath, ($manifest | ConvertTo-Json -Depth 4) + "`n", $utf8NoBom)
Write-Host "Manifest: $manifestPath"
