# PeltyMail: Windows PowerShell twin of Makefile
# Usage:  .\make.ps1 setup
#         .\make.ps1 dev
# Or:     .\make.cmd setup

param(
    [Parameter(Position = 0)]
    [ValidateSet("help", "setup", "env", "server", "web", "dev", "dev-app", "build", "docker", "clean")]
    [string]$Target = "help",
    # dev-app: start with a copy of the installed app's data
    [switch]$Copy
)

$ErrorActionPreference = "Stop"
$Root = $PSScriptRoot

function Invoke-Env {
    $envPath = Join-Path $Root ".env"
    if (Test-Path $envPath) {
        Write-Host ".env already exists"
        return
    }
    $example = Join-Path $Root ".env.example"
    (Get-Content $example) `
        -replace '^PELTYMAIL_PUBLIC_URL=.*', 'PELTYMAIL_PUBLIC_URL=http://localhost:5173' |
        Set-Content -Path $envPath -Encoding utf8
    Write-Host "Created .env (PELTYMAIL_PUBLIC_URL=http://localhost:5173)"
}

function Invoke-Setup {
    Invoke-Env
    Push-Location (Join-Path $Root "web")
    try { pnpm install }
    finally { Pop-Location }
}

# Rebuild + restart the server when Rust sources change (needs cargo-watch).
function Get-ServerArgs {
    $hasWatch = (cargo --list) -match '^\s+watch\b'
    if ($hasWatch) {
        return @("watch", "-w", "src", "-w", "Cargo.toml", "-x", "run")
    }
    Write-Host "Tip: 'cargo install cargo-watch' to auto-restart the server on changes." -ForegroundColor Yellow
    return @("run")
}

function Invoke-Server {
    Push-Location (Join-Path $Root "server")
    try { cargo @(Get-ServerArgs) }
    finally { Pop-Location }
}

function Invoke-Web {
    Push-Location (Join-Path $Root "web")
    try { pnpm dev }
    finally { Pop-Location }
}

function Invoke-Dev {
    $serverDir = Join-Path $Root "server"
    $cargo = Get-Command cargo -ErrorAction Stop
    $proc = Start-Process -FilePath $cargo.Source `
        -ArgumentList (Get-ServerArgs) `
        -WorkingDirectory $serverDir `
        -PassThru `
        -NoNewWindow
    try {
        Invoke-Web
    }
    finally {
        if ($proc -and -not $proc.HasExited) {
            # kill the whole tree: cargo-watch -> cargo -> peltymail
            taskkill /T /F /PID $proc.Id 2>$null | Out-Null
        }
        Get-Process -Name "peltymail" -ErrorAction SilentlyContinue | Stop-Process -Force -ErrorAction SilentlyContinue
    }
}

# The desktop app through "tauri dev". Its data is apart from that of an installed app.
function Invoke-DevApp {
    $env:PELTYMAIL_DEV_WEB_PORT = "5174"
    $env:PELTYMAIL_DEV_API_PORT = "5175"
    if ($Copy) { $env:PELTYMAIL_DEV_COPY = [string](Get-Date).Ticks }
    Push-Location (Join-Path $Root "web")
    try { pnpm install }
    finally { Pop-Location }
    Push-Location (Join-Path $Root "desktop")
    try { npx --yes "@tauri-apps/cli@2.13.1" dev --no-dev-server --config tauri.dev.json }
    finally {
        Pop-Location
        Remove-Item Env:PELTYMAIL_DEV_WEB_PORT, Env:PELTYMAIL_DEV_API_PORT
        Remove-Item Env:PELTYMAIL_DEV_COPY -ErrorAction SilentlyContinue
    }
}

function Invoke-Build {
    Push-Location (Join-Path $Root "web")
    try {
        pnpm install
        pnpm build
    }
    finally { Pop-Location }

    Push-Location (Join-Path $Root "server")
    try { cargo build --release }
    finally { Pop-Location }
}

function Invoke-Docker {
    Push-Location $Root
    try { docker compose up --build }
    finally { Pop-Location }
}

function Invoke-Clean {
    $dist = Join-Path $Root "web\dist"
    $target = Join-Path $Root "server\target"
    if (Test-Path $dist) { Remove-Item -Recurse -Force $dist }
    if (Test-Path $target) { Remove-Item -Recurse -Force $target }
    Write-Host "Cleaned web/dist and server/target"
}

function Show-Help {
    Write-Host ""
    Write-Host "  .\make.ps1 setup    install web deps + create .env for local Vite"
    Write-Host "  .\make.ps1 server   run Rust API on :8080 (auto-restarts on save)"
    Write-Host "  .\make.ps1 web      run Vite on :5173 (proxies /api -> :8080)"
    Write-Host "  .\make.ps1 dev      run API + web together"
    Write-Host "  .\make.ps1 dev-app  run the desktop app with live reload (its own data)"
    Write-Host "                       -Copy starts with a copy of the installed app's data"
    Write-Host "  .\make.ps1 build    production web + release binary"
    Write-Host "  .\make.ps1 docker   docker compose up --build"
    Write-Host "  .\make.ps1 clean    remove web/dist and server/target"
    Write-Host ""
    Write-Host "  Linux/macOS: use make <target> instead"
    Write-Host ""
}

switch ($Target) {
    "help"   { Show-Help }
    "setup"  { Invoke-Setup }
    "env"    { Invoke-Env }
    "server" { Invoke-Server }
    "web"    { Invoke-Web }
    "dev"    { Invoke-Dev }
    "dev-app" { Invoke-DevApp }
    "build"  { Invoke-Build }
    "docker" { Invoke-Docker }
    "clean"  { Invoke-Clean }
}
