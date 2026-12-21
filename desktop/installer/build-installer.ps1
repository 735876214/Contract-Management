param(
    [switch]$SkipWebBuild,
    [switch]$SkipCargoBuild
)

$ErrorActionPreference = 'Stop'

$here = $PSScriptRoot
$desktopDir = Split-Path -Parent $here
$root = Split-Path -Parent $desktopDir
$webDir = Join-Path $root 'web'
$tauriDir = Join-Path $desktopDir 'src-tauri'
$distDir = Join-Path $here 'dist'
$tmpDir = Join-Path $root '.tmp-build'
New-Item -ItemType Directory -Force -Path $distDir, $tmpDir | Out-Null
$env:TEMP = $tmpDir
$env:TMP = $tmpDir

if (-not $SkipWebBuild) {
    Write-Host '[1/3] 构建前端 web/dist ...'
    Push-Location $webDir
    npm run build
    if ($LASTEXITCODE -ne 0) { Pop-Location; throw "web build failed: $LASTEXITCODE" }
    Pop-Location
}

if (-not $SkipCargoBuild) {
    Write-Host '[2/3] cargo build --release (cms-desktop) ...'
    Push-Location $tauriDir
    cargo build --release
    if ($LASTEXITCODE -ne 0) { Pop-Location; throw "cargo build failed: $LASTEXITCODE" }
    Pop-Location
}

$releaseDir = Join-Path $tauriDir 'target\release'
foreach ($required in @('cms-desktop.exe', 'WebView2Loader.dll')) {
    if (-not (Test-Path (Join-Path $releaseDir $required))) {
        throw "缺少构建产物：$releaseDir\$required"
    }
}

Write-Host '[3/3] makensis 直接编译 NSIS 安装包 ...'
$makensis = $null
$candidates = @()
$tauriCache = Join-Path $env:LOCALAPPDATA 'tauri'
if (Test-Path $tauriCache) {
    $candidates += Get-ChildItem $tauriCache -Recurse -Filter 'makensis.exe' -ErrorAction SilentlyContinue |
        Sort-Object FullName -Descending |
        ForEach-Object { $_.FullName }
}
$candidates += @(
    'C:\Program Files (x86)\NSIS\makensis.exe',
    'C:\Program Files\NSIS\makensis.exe'
)
$makensis = $candidates | Where-Object { $_ -and (Test-Path $_) } | Select-Object -First 1
if (-not $makensis) {
    $cmd = Get-Command makensis -ErrorAction SilentlyContinue
    if ($cmd) { $makensis = $cmd.Source }
}
if (-not $makensis) {
    throw '未找到 makensis.exe（请安装 NSIS 或先通过 Tauri 缓存生成）'
}
Write-Host "使用 makensis: $makensis"

Push-Location $here
& $makensis /V2 'cms-desktop.nsi'
$code = $LASTEXITCODE
Pop-Location
if ($code -ne 0) { throw "makensis failed: $code" }

Get-ChildItem $distDir -Filter '*.exe' | Sort-Object LastWriteTime -Descending | Select-Object Name, Length, LastWriteTime
