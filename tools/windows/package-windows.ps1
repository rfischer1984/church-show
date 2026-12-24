# Builds the Windows release on a Windows PC (the Mac does it with tools/package-windows-installers.sh):
#   dist\windows\Church-Show-<version>-alpha-windows-x64\  (the app folder)
#   dist\windows\Church-Show-<version>-alpha-windows-x64.zip, .msi and -Setup.exe
# Needs: Rust (stable-msvc), Visual Studio Build Tools with C++, Python 3 (py), and WiX 5:
#   dotnet tool install wix --version 5.0.2 --tool-path "$env:LOCALAPPDATA\ChurchShowBuild\tools\wix"
# Build output goes to %LOCALAPPDATA%\ChurchShowBuild\target, outside OneDrive.
#   powershell -ExecutionPolicy Bypass -File tools\windows\package-windows.ps1 [-SkipAppBuild]
param([switch]$SkipAppBuild)
$ErrorActionPreference = 'Stop'
$root = Resolve-Path (Join-Path $PSScriptRoot '..\..')
Set-Location $root
if (-not $env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR = Join-Path $env:LOCALAPPDATA 'ChurchShowBuild\target' }
$cargo = Join-Path $env:USERPROFILE '.cargo\bin\cargo.exe'
if (-not (Test-Path $cargo)) { $cargo = 'cargo' }

$version = ((Get-Content Cargo.toml) -match '^version = "(.*)"' | Select-Object -First 1) -replace '^version = "(.*)"', '$1'
$release = ((Get-Content CHANGELOG.md -Encoding UTF8) -match "^## $([regex]::Escape($version)) ([a-z]+)" | Select-Object -First 1) -replace "^## $([regex]::Escape($version)) ([a-z]+).*", '$1'
$name = "Church-Show-$version$(if ($release) { "-$release" })-windows-x64"
$out = Join-Path $root "dist\windows\$name"

# Server settings for official builds (tools/release-servers.sh, which git ignores).
$servers = Join-Path $root 'tools\release-servers.sh'
if (Test-Path $servers) {
  foreach ($line in Get-Content $servers) {
    if ($line -match '^export (CHURCH_SHOW_[A-Z_]+)="(.*)"$') { Set-Item -Path "env:$($Matches[1])" -Value $Matches[2] }
  }
  Write-Host "==> update server: $env:CHURCH_SHOW_UPDATE_SERVER"
} else {
  throw "tools\release-servers.sh is missing. Copy tools\release-servers.example.sh and fill it in."
}

if (-not $SkipAppBuild) {
  Write-Host "==> building $name"
  & $cargo build --release --features native-workspace --bin present --example makeicon
  if ($LASTEXITCODE) { throw "cargo build failed ($LASTEXITCODE)" }
}

Remove-Item -Recurse -Force $out, "$out.zip" -ErrorAction SilentlyContinue
New-Item -ItemType Directory -Force $out | Out-Null
Copy-Item (Join-Path $env:CARGO_TARGET_DIR 'release\present.exe') (Join-Path $out 'Church Show.exe')
# Microsoft's WebView2 loader, redistributable, from the webview2-com-sys crate.
$loader = Get-ChildItem "$env:USERPROFILE\.cargo\registry\src\*\webview2-com-sys-*\x64\WebView2Loader.dll" | Sort-Object FullName | Select-Object -Last 1
Copy-Item $loader.FullName $out
Copy-Item CHANGELOG.md, docs\THIRD_PARTY.md $out
# libmpv (LGPL) plays the videos Media Foundation can't; see vendor\libmpv\README.md.
Expand-Archive -Force vendor\libmpv\windows-x64\libmpv-2.zip $out
if (-not (Test-Path (Join-Path $out 'libmpv-2.dll'))) { throw 'libmpv-2.dll is missing from vendor\libmpv\windows-x64\libmpv-2.zip' }
# Listen's speech engine (whisper.cpp, MIT); see vendor\whisper\README.md.
Copy-Item vendor\whisper\windows-x64\cs_listen.dll $out

Write-Host '==> icon'
$icons = Join-Path ([IO.Path]::GetTempPath()) "church-show-icons-$PID"
New-Item -ItemType Directory -Force $icons | Out-Null
foreach ($sz in 16, 24, 32, 48, 64, 128, 256) {
  & (Join-Path $env:CARGO_TARGET_DIR 'release\examples\makeicon.exe') (Join-Path $icons "$sz.png") $sz
  if ($LASTEXITCODE) { throw "makeicon failed for $sz" }
}
# A .ico file is a small header plus PNG images (supported since Windows Vista).
$sizes = 16, 24, 32, 48, 64, 128, 256
$pngs = $sizes | ForEach-Object { , [IO.File]::ReadAllBytes((Join-Path $icons "$_.png")) }
$ms = New-Object IO.MemoryStream; $w = New-Object IO.BinaryWriter($ms)
$w.Write([uint16]0); $w.Write([uint16]1); $w.Write([uint16]$sizes.Count)
$offset = 6 + 16 * $sizes.Count
for ($i = 0; $i -lt $sizes.Count; $i++) {
  $s = $sizes[$i] % 256
  $w.Write([byte]$s); $w.Write([byte]$s); $w.Write([byte]0); $w.Write([byte]0)
  $w.Write([uint16]1); $w.Write([uint16]32); $w.Write([uint32]$pngs[$i].Length); $w.Write([uint32]$offset)
  $offset += $pngs[$i].Length
}
foreach ($p in $pngs) { $w.Write($p) }
[IO.File]::WriteAllBytes((Join-Path $out 'Church Show.ico'), $ms.ToArray())
Remove-Item -Recurse -Force $icons

# The README is the one tools/package-windows.sh writes, so both stay the same.
$sh = Get-Content tools\package-windows.sh -Raw -Encoding UTF8
$readme = [regex]::Match($sh, '(?s)<<TXT\r?\n(.*?)\r?\nTXT').Groups[1].Value
$readme = $readme.Replace('${RELEASE:+ $RELEASE}', $(if ($release) { " $release" } else { '' })).Replace('$VERSION', $version).Replace('\\', '\')
[IO.File]::WriteAllText((Join-Path $out 'README.txt'), ($readme -replace "`r?`n", "`r`n") + "`r`n")

Write-Host '==> zip'
Compress-Archive -Path $out -DestinationPath "$out.zip"

Write-Host '==> installers'
$runtime = Join-Path $root '.build-tools\downloads\MicrosoftEdgeWebview2Setup.exe'
if (-not (Test-Path $runtime)) {
  New-Item -ItemType Directory -Force (Split-Path $runtime) | Out-Null
  Invoke-WebRequest 'https://go.microsoft.com/fwlink/p/?LinkId=2124703' -OutFile $runtime -UseBasicParsing
}
if ((Get-AuthenticodeSignature $runtime).Status -ne 'Valid') { throw "$runtime isn't signed by Microsoft" }
& py -3 tools\windows\build-installers.py --version $version --payload $out
if ($LASTEXITCODE) { throw "build-installers failed ($LASTEXITCODE)" }
Write-Host "done: dist\windows\$name-Setup.exe"
