$ErrorActionPreference = 'Stop'
$repo = Split-Path -Parent $PSScriptRoot
$wasmBindgen = Get-Command wasm-bindgen -ErrorAction SilentlyContinue
if (-not $wasmBindgen) {
    throw 'Install the renderer tooling with cargo install wasm-bindgen-cli --version 0.2.130 --locked.'
}

Push-Location -LiteralPath $repo
try {
    $reported = & $wasmBindgen.Source --version
    if ($LASTEXITCODE -ne 0 -or $reported -ne 'wasm-bindgen 0.2.130') {
        throw 'The renderer requires wasm-bindgen-cli 0.2.130.'
    }
    $metadata = & cargo metadata --format-version 1 --no-deps --locked
    if ($LASTEXITCODE -ne 0) { throw 'Cargo metadata could not be read.' }
    $metadata = $metadata | ConvertFrom-Json
    & cargo build --locked --release -p hf-access-desk-renderer --target wasm32-unknown-unknown
    if ($LASTEXITCODE -ne 0) { throw 'The Rust renderer build failed.' }
    $wasm = Join-Path $metadata.target_directory 'wasm32-unknown-unknown\release\hf_access_desk_renderer.wasm'
    $assets = Join-Path $repo 'target\renderer'
    $appAssets = Join-Path $assets 'app'
    New-Item -ItemType Directory -Force -Path $appAssets | Out-Null
    Copy-Item -Path (Join-Path $repo 'public\*') -Destination $assets -Recurse -Force
    & $wasmBindgen.Source $wasm --target web --out-dir $appAssets --no-typescript
    if ($LASTEXITCODE -ne 0) { throw 'The WebAssembly bindings could not be generated.' }
} finally {
    Pop-Location
}
