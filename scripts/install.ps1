<#
  PeltyMail installer for Windows (x64, x86 and ARM64).

    irm https://raw.githubusercontent.com/mythicalltd/peltymail/main/scripts/install.ps1 | iex
    & ([scriptblock]::Create((irm …/install.ps1))) -Nightly -Startup

  -Nightly        install the nightly build instead of the latest stable release
  -Version v1.2.3 install a specific release
  -Dir PATH       install folder (default: %LOCALAPPDATA%\PeltyMail)
  -Startup        start PeltyMail at logon (scheduled task) and start it now

  Re-running updates an existing install in place; .env and data\ are kept.
#>
param(
  [switch]$Nightly,
  [string]$Version = "",
  [string]$Dir = (Join-Path $env:LOCALAPPDATA "PeltyMail"),
  [switch]$Startup,
  [string]$Repo = "mythicalltd/peltymail"
)
$ErrorActionPreference = "Stop"
$ProgressPreference = "SilentlyContinue"
function Say($m) { Write-Host "==> $m" -ForegroundColor Magenta }

$arch = switch ($env:PROCESSOR_ARCHITECTURE) {
  "AMD64" { "x86_64" }
  "ARM64" { "aarch64" }
  "x86"   { if ($env:PROCESSOR_ARCHITEW6432 -eq "AMD64") { "x86_64" } elseif ($env:PROCESSOR_ARCHITEW6432 -eq "ARM64") { "aarch64" } else { "i686" } }
  default { throw "Unsupported CPU: $env:PROCESSOR_ARCHITECTURE" }
}
$target = "$arch-pc-windows-msvc"
$channel = "stable"
if ($Nightly) { $Version = "nightly"; $channel = "nightly" }
$api = if ($Version) { "https://api.github.com/repos/$Repo/releases/tags/$Version" } else { "https://api.github.com/repos/$Repo/releases/latest" }

Say "Looking up the $(if ($Version) { $Version } else { 'latest' }) release of $Repo for $target"
$headers = @{
  Accept = "application/vnd.github+json"
  "User-Agent" = "PeltyMail-install/1 (+https://github.com/$Repo)"
}
$token = if ($env:GITHUB_TOKEN) { $env:GITHUB_TOKEN } elseif ($env:GH_TOKEN) { $env:GH_TOKEN } else { $null }
if ($token) { $headers["Authorization"] = "Bearer $token" }
$release = Invoke-RestMethod -Uri $api -Headers $headers
$asset = $release.assets | Where-Object { $_.name -like "*-$target.zip" } | Select-Object -First 1
if (-not $asset) { throw "This release has no build for $target" }
$sums = $release.assets | Where-Object { $_.name -eq "SHA256SUMS.txt" } | Select-Object -First 1

$tmp = Join-Path ([IO.Path]::GetTempPath()) ("peltymail-" + [guid]::NewGuid())
New-Item -ItemType Directory $tmp | Out-Null
try {
  $zip = Join-Path $tmp $asset.name
  Say "Downloading $($asset.name)"
  Invoke-WebRequest -Uri $asset.browser_download_url -OutFile $zip
  if ($sums) {
    $line = (Invoke-RestMethod -Uri $sums.browser_download_url) -split "`n" | Where-Object { $_ -match [regex]::Escape($asset.name) } | Select-Object -First 1
    $expected = ($line -split "\s+")[0].ToLower()
    $actual = (Get-FileHash $zip -Algorithm SHA256).Hash.ToLower()
    if ($expected -ne $actual) { throw "Checksum mismatch for $($asset.name)" }
    Say "Checksum OK"
  }
  Expand-Archive $zip -DestinationPath $tmp
  $src = Join-Path $tmp ($asset.name -replace "\.zip$", "")

  Get-Process peltymail -ErrorAction SilentlyContinue | Where-Object { $_.Path -like "$Dir*" } | Stop-Process -Force
  New-Item -ItemType Directory -Force $Dir | Out-Null
  $exe = Join-Path $Dir "peltymail.exe"
  if (Test-Path $exe) {
    Say "Updating existing install in $Dir (keeping .env and data\)"
    Copy-Item $exe (Join-Path $Dir "peltymail.bak.exe") -Force
    Remove-Item (Join-Path $Dir "web.bak") -Recurse -Force -ErrorAction SilentlyContinue
    if (Test-Path (Join-Path $Dir "web")) { Move-Item (Join-Path $Dir "web") (Join-Path $Dir "web.bak") }
  }
  Copy-Item (Join-Path $src "peltymail.exe") $exe -Force
  Copy-Item (Join-Path $src "web") (Join-Path $Dir "web") -Recurse -Force
  foreach ($f in ".env.example", "LICENSE", "README.md") { Copy-Item (Join-Path $src $f) $Dir -Force }
  $envFile = Join-Path $Dir ".env"
  if (-not (Test-Path $envFile)) {
    Copy-Item (Join-Path $Dir ".env.example") $envFile
    Add-Content $envFile "`nPELTYMAIL_UPDATE_CHANNEL=$channel"
  }
} finally {
  Remove-Item $tmp -Recurse -Force -ErrorAction SilentlyContinue
}
& $exe --version

if ($Startup) {
  $action = New-ScheduledTaskAction -Execute $exe -WorkingDirectory $Dir
  $trigger = New-ScheduledTaskTrigger -AtLogOn -User $env:USERNAME
  $settings = New-ScheduledTaskSettingsSet -AllowStartIfOnBatteries -DontStopIfGoingOnBatteries -ExecutionTimeLimit ([TimeSpan]::Zero) -RestartCount 3 -RestartInterval (New-TimeSpan -Minutes 1)
  Register-ScheduledTask -TaskName "PeltyMail" -Action $action -Trigger $trigger -Settings $settings -Force | Out-Null
  Start-ScheduledTask -TaskName "PeltyMail"
  Say "PeltyMail starts at logon (scheduled task 'PeltyMail') and is running now"
}

Say "Installed to $Dir"
Write-Host "    1. Edit $envFile (at least PELTYMAIL_PUBLIC_URL)"
if (-not $Startup) { Write-Host "    2. Start: cd `"$Dir`"; .\peltymail.exe" }
Write-Host "    Updates: Settings -> Server -> Updates, or peltymail.exe update"
