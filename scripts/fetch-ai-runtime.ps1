<#
.SYNOPSIS
  Makes the AI runtime AniCraft's Windows installer carries (docs/assistant.md): a private
  Node.js and npm, with Codex installed beside them, so the AI Assistant's
  "your own plan" services work on a computer with no Node.js and need no download to install.

.DESCRIPTION
  Writes <Out>\node (the official Node.js zip for the architecture, checked against the
  SHA256SUMS Node publishes) and <Out>\apps (an npm prefix holding @openai/codex,
  Apache-2.0). Claude Code is not included: Anthropic's licence does not let it be passed on in
  another installer, so AniCraft installs it on first use instead. Gemini runs through
  Antigravity, which installs from Google's own installer.

  Needs the internet while it runs; the installer it feeds then installs offline. Pass the result
  to packaging\windows\package.ps1 -AiRuntime <Out>.

.EXAMPLE
  pwsh scripts/fetch-ai-runtime.ps1 -Arch x64
  pwsh packaging/windows/package.ps1 -Arch x64 -AiRuntime $env:TEMP\anicraft-ai-runtime\x64
#>
param(
  [ValidateSet('x64', 'x86', 'arm64')] [string] $Arch = 'x64',
  # A Node.js version such as 22.12.0; empty: the newest LTS release.
  [string] $NodeVersion = '',
  [string] $Out = ''
)
$ErrorActionPreference = 'Stop'
$Root = (Resolve-Path (Join-Path $PSScriptRoot '..')).Path
# A short folder: Node.js and npm go deep, and Windows tools skip files past 260 characters.
$Work = Join-Path ([IO.Path]::GetTempPath()) 'anicraft-ai-runtime'
if (-not $Out) { $Out = Join-Path $Work $Arch }

if (-not $NodeVersion) {
  $index = Invoke-RestMethod 'https://nodejs.org/dist/index.json'
  $lts = $index | Where-Object { $_.lts -and ($_.files -contains "win-$Arch-zip") } | Select-Object -First 1
  if (-not $lts) { throw "no Node.js LTS release has a win-$Arch zip" }
  $NodeVersion = $lts.version.TrimStart('v')
}
$Name = "node-v$NodeVersion-win-$Arch"
$Base = "https://nodejs.org/dist/v$NodeVersion"
$Tmp = Join-Path $Work 'download'
New-Item -ItemType Directory -Force -Path $Tmp | Out-Null
$Zip = Join-Path $Tmp "$Name.zip"

Write-Output "==> Node.js $NodeVersion ($Arch)"
Invoke-WebRequest -UseBasicParsing "$Base/$Name.zip" -OutFile $Zip
$Sums = (Invoke-WebRequest -UseBasicParsing "$Base/SHASUMS256.txt").Content
$Expected = ($Sums -split "`n" | Where-Object { $_ -match " $([regex]::Escape("$Name.zip"))$" } | ForEach-Object { ($_ -split '\s+')[0] }) | Select-Object -First 1
if (-not $Expected) { throw "SHASUMS256.txt has no line for $Name.zip" }
$Actual = (Get-FileHash -Algorithm SHA256 $Zip).Hash.ToLowerInvariant()
if ($Actual -ne $Expected.ToLowerInvariant()) { throw "checksum mismatch for $Name.zip: expected $Expected, got $Actual" }

Remove-Item -Recurse -Force $Out -ErrorAction SilentlyContinue
New-Item -ItemType Directory -Force -Path $Out | Out-Null
Remove-Item -Recurse -Force (Join-Path $Tmp $Name) -ErrorAction SilentlyContinue
Expand-Archive -LiteralPath $Zip -DestinationPath $Tmp -Force
Move-Item (Join-Path $Tmp $Name) (Join-Path $Out 'node')

$Npm = Join-Path $Out 'node\npm.cmd'
if (-not (Test-Path (Join-Path $Out 'node\node_modules\npm\bin\npm-prefix.js'))) { throw "Node.js didn't unpack whole into $Out (a path too long?): pass a shorter -Out" }
$Apps = Join-Path $Out 'apps'
New-Item -ItemType Directory -Force -Path $Apps | Out-Null
# The bundled Node.js first on PATH, so npm and the apps' launchers use it.
$env:PATH = (Join-Path $Out 'node') + ';' + $env:PATH
Write-Output '==> Codex'
# npm writes its warnings ("deprecated …") to stderr, which Windows PowerShell 5.1 would turn into
# errors under 'Stop': its exit code says whether it worked.
$ErrorActionPreference = 'Continue'
& $Npm install -g --no-fund --no-audit --prefix $Apps '@openai/codex@latest' 2>&1 | ForEach-Object { "    $_" }
$NpmExit = $LASTEXITCODE
$ErrorActionPreference = 'Stop'
if ($NpmExit -ne 0) { throw "npm install failed with exit code $NpmExit" }

# What is inside, for the notices and for anyone checking the installer.
$Lines = @("Node.js $NodeVersion ($Name.zip, SHA-256 $Actual): MIT; npm: Artistic-2.0 (node\LICENSE)")
foreach ($p in @('@openai/codex')) {
  $pkg = Get-Content -Raw (Join-Path $Apps "node_modules\$p\package.json") | ConvertFrom-Json
  $Lines += "$p $($pkg.version): $($pkg.license)"
}
Set-Content -LiteralPath (Join-Path $Out 'CONTENTS.txt') -Encoding utf8 -Value $Lines
$Lines | ForEach-Object { Write-Output "    $_" }
Write-Output "==> $Out"
