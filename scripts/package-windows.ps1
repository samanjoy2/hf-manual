param([string]$Makensis)

$ErrorActionPreference = 'Stop'
$repo = Split-Path -Parent $PSScriptRoot
Push-Location -LiteralPath $repo
try {
    if (-not $Makensis) {
        $command = Get-Command makensis.exe -ErrorAction SilentlyContinue
        if ($command) {
            $Makensis = $command.Source
        } else {
            $Makensis = Join-Path ${env:ProgramFiles(x86)} 'NSIS\makensis.exe'
        }
    }
    if (-not (Test-Path -LiteralPath $Makensis -PathType Leaf)) {
        throw 'Install NSIS or pass the full path to makensis.exe with -Makensis.'
    }
    $Makensis = (Resolve-Path -LiteralPath $Makensis).Path

    $rust = & rustc -vV
    if ($LASTEXITCODE -ne 0 -or $rust -notcontains 'host: x86_64-pc-windows-msvc') {
        throw 'The installer build requires the x86_64-pc-windows-msvc Rust toolchain.'
    }
    $metadata = & cargo metadata --format-version 1 --no-deps --locked
    if ($LASTEXITCODE -ne 0) { throw 'Cargo metadata could not be read.' }
    $metadata = $metadata | ConvertFrom-Json
    $package = $metadata.packages | Where-Object name -eq 'hf-access-desk'
    & (Join-Path $PSScriptRoot 'build-renderer.ps1')
    & cargo build --release --locked
    if ($LASTEXITCODE -ne 0) { throw 'The Rust release build failed.' }

    $binary = Join-Path $metadata.target_directory 'release\hf-access-desk.exe'
    $dist = New-Item -ItemType Directory -Force -Path (Join-Path $repo 'dist')
    $filename = "HF-Access-Desk-Setup-$($package.version).exe"
    $installer = Join-Path $dist.FullName $filename
    & $Makensis '/V2' "/DAPP_VERSION=$($package.version)" "/DAPP_BINARY=$binary" "/DOUTPUT=$installer" 'installer\windows.nsi'
    if ($LASTEXITCODE -ne 0) { throw 'The NSIS installer build failed.' }

    $hash = (Get-FileHash -Algorithm SHA256 -LiteralPath $installer).Hash.ToLowerInvariant()
    [IO.File]::WriteAllText("$installer.sha256", "$hash  $filename`n")
    Get-Item -LiteralPath $installer, "$installer.sha256"
} finally {
    Pop-Location
}
