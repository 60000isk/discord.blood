# Run from any directory after blood pkg fetch. No Discord credentials needed.
$ErrorActionPreference = 'Stop'
if (-not (Get-Command cmake -ErrorAction SilentlyContinue)) { throw 'Install CMake and add it to PATH to build libopus.' }
Push-Location (Split-Path -Parent $PSScriptRoot)
try {
    $manifest = 'voice/native/Cargo.toml'
    $target = 'voice/native/target'
    cargo test --locked --release --manifest-path $manifest --target-dir $target
    if ($LASTEXITCODE) { throw 'Davey tests failed' }
    cargo build --locked --release --manifest-path $manifest --target-dir $target
    if ($LASTEXITCODE) { throw 'Davey bridge build failed' }
    New-Item -ItemType Directory -Force voice/lib | Out-Null
    Copy-Item "$target/release/discord_blood_dave.dll.lib" voice/lib/discord_blood_dave.lib
    Copy-Item "$target/release/discord_blood_dave.dll" ./discord_blood_dave.dll
    blood build voice.main -o voice_bot.exe
    if ($LASTEXITCODE) { throw 'Blood voice build failed' }
    ./voice_bot.exe check
    if ($LASTEXITCODE) { throw 'Blood to Davey bridge test failed' }
} finally {
    Pop-Location
}
