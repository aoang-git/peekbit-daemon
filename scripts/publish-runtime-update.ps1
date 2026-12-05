<#
.SYNOPSIS
  打包发布 Agent_Status_Runtime 的 agent-status-setup.exe 到 peekbit-cloud/public-dist/updates/runtime/ 并更新 latest.json。
.EXAMPLE
  .\scripts\publish-runtime-update.ps1 -Version "0.3.0" -Notes "Agent_Status_Runtime v0.3.0" -Deploy
#>
param(
  [Parameter(Mandatory = $true)]
  [string]$Version,
  [string]$SetupExePath = "D:\Github\Agent_Status_Runtime\bin\agent-status-setup.exe",
  [string]$Notes = "Agent_Status_Runtime 更新",
  [string]$BaseUrl = "https://peekbit.aoangen.top/updates/runtime",
  [switch]$Deploy
)

$ErrorActionPreference = 'Stop'

if (-not (Test-Path -LiteralPath $SetupExePath)) {
  throw "未找到安装程序：$SetupExePath"
}

$DaemonDir = Split-Path -Parent $PSScriptRoot
$CloudDist = Join-Path (Split-Path -Parent $DaemonDir) "peekbit-cloud\public-dist"
$CleanVer = $Version.TrimStart('v', 'V')

$TargetDir = Join-Path $CloudDist "updates\runtime\releases\v$CleanVer"
New-Item -ItemType Directory -Path $TargetDir -Force | Out-Null

$FileName = "agent-status-setup.exe"
$DestExe = Join-Path $TargetDir $FileName
Copy-Item -LiteralPath $SetupExePath -Destination $DestExe -Force

$Sha256 = (Get-FileHash -LiteralPath $DestExe -Algorithm SHA256).Hash.ToLowerInvariant()
$Manifest = [ordered]@{
  version   = $CleanVer
  notes     = $Notes
  pub_date  = (Get-Date).ToUniversalTime().ToString("yyyy-MM-ddTHH:mm:ssZ")
  platforms = [ordered]@{
    "windows-x86_64" = [ordered]@{
      url    = "$($BaseUrl.TrimEnd('/'))/releases/v$CleanVer/$FileName"
      sha256 = $Sha256
    }
  }
}

$LatestJsonPath = Join-Path $CloudDist "updates\runtime\latest.json"
$Utf8NoBom = [System.Text.UTF8Encoding]::new($false)
[System.IO.File]::WriteAllText($LatestJsonPath, ($Manifest | ConvertTo-Json -Depth 6), $Utf8NoBom)

Write-Host "已生成 Runtime 更新清单：$LatestJsonPath" -ForegroundColor Green
Write-Host "SHA-256: $Sha256" -ForegroundColor Cyan

if ($Deploy) {
  Write-Host "正在同步到 peekbit-server:/srv/peekbit/dist/ ..." -ForegroundColor Cyan
  scp -r "$CloudDist\*" peekbit-server:/srv/peekbit/dist/
  if ($LASTEXITCODE -ne 0) { throw "scp 同步失败" }
  Write-Host "同步完成！" -ForegroundColor Green
}
