<#
.SYNOPSIS
  构建带签名的 PeekBit Daemon NSIS 安装包，并生成 peekbit-cloud/public-dist/updates/daemon/latest.json。
.DESCRIPTION
  日常发版优先走 GitHub Actions（push v* tag）；本脚本仅用于本地应急构建或手动补传。
.EXAMPLE
  .\scripts\publish-daemon-update.ps1 -Notes "修复串口重连并新增自动更新" -Deploy
#>
param(
  [string]$KeyPath = "$HOME\.tauri\peekbit-daemon.key",
  [string]$KeyPassword = "",
  [string]$Notes = "PeekBit Daemon 更新",
  [string]$BaseUrl = "https://peekbit.aoangen.top/updates/daemon",
  [switch]$SkipBuild,
  [switch]$Deploy
)

$ErrorActionPreference = 'Stop'

$DaemonDir = Split-Path -Parent $PSScriptRoot
$CloudDist = Join-Path (Split-Path -Parent $DaemonDir) "peekbit-cloud\public-dist"
$TauriConf = Get-Content -Raw -LiteralPath (Join-Path $DaemonDir "src-tauri\tauri.conf.json") | ConvertFrom-Json
$Version = $TauriConf.version

if (-not (Test-Path -LiteralPath $KeyPath)) {
  throw "未找到 Tauri 签名私钥：$KeyPath"
}

if (-not $SkipBuild) {
  $env:TAURI_SIGNING_PRIVATE_KEY = (Get-Content -Raw -LiteralPath $KeyPath).Trim()
  if ($KeyPassword -ne "") {
    $env:TAURI_SIGNING_PRIVATE_KEY_PASSWORD = $KeyPassword
  }
  Push-Location $DaemonDir
  try {
    npm run tauri build
    if ($LASTEXITCODE -ne 0) { throw "tauri build 失败（退出码 $LASTEXITCODE）" }
  } finally {
    Pop-Location
  }
}

$NsisDir = Join-Path $DaemonDir "src-tauri\target\release\bundle\nsis"
$SetupExe = Get-ChildItem -Path $NsisDir -Filter "*_${Version}_*-setup.exe" | Sort-Object LastWriteTime -Descending | Select-Object -First 1
if (-not $SetupExe) {
  throw "未在 $NsisDir 找到版本 $Version 的 *-setup.exe 产物"
}
$SigFile = "$($SetupExe.FullName).sig"
if (-not (Test-Path -LiteralPath $SigFile)) {
  throw "未找到签名文件：$SigFile（请确认构建时已设置 TAURI_SIGNING_PRIVATE_KEY）"
}

$ReleaseRelDir = "releases/v$Version"
$TargetDir = Join-Path $CloudDist "updates\daemon\releases\v$Version"
New-Item -ItemType Directory -Path $TargetDir -Force | Out-Null

$FileName = "peekbit-daemon_${Version}_x64-setup.exe"
Copy-Item -LiteralPath $SetupExe.FullName -Destination (Join-Path $TargetDir $FileName) -Force
Copy-Item -LiteralPath $SigFile -Destination (Join-Path $TargetDir "$FileName.sig") -Force

$Signature = (Get-Content -Raw -LiteralPath $SigFile).Trim()
$Manifest = [ordered]@{
  version   = $Version
  notes     = $Notes
  pub_date  = (Get-Date).ToUniversalTime().ToString("yyyy-MM-ddTHH:mm:ssZ")
  platforms = [ordered]@{
    "windows-x86_64" = [ordered]@{
      signature = $Signature
      url       = "$($BaseUrl.TrimEnd('/'))/$ReleaseRelDir/$FileName"
    }
  }
}

$LatestJsonPath = Join-Path $CloudDist "updates\daemon\latest.json"
$Utf8NoBom = [System.Text.UTF8Encoding]::new($false)
[System.IO.File]::WriteAllText($LatestJsonPath, ($Manifest | ConvertTo-Json -Depth 6), $Utf8NoBom)

Write-Host "已生成更新清单：$LatestJsonPath" -ForegroundColor Green
Write-Host "安装包已复制到：$(Join-Path $TargetDir $FileName)" -ForegroundColor Green

if ($Deploy) {
  Write-Host "正在同步到 peekbit-server:/srv/peekbit/dist/updates/daemon/ ..." -ForegroundColor Cyan
  # 只同步 daemon 子树；registry/runtime 与 daemon CI 产物不要被本地旧镜像覆盖
  scp -r "$CloudDist\updates\daemon\*" peekbit-server:/srv/peekbit/dist/updates/daemon/
  if ($LASTEXITCODE -ne 0) { throw "scp 同步失败" }
  Write-Host "同步完成！" -ForegroundColor Green
}
