# Records one take of the demo video (docs/superpowers/specs/2026-11-27-demo-video-design.md): builds the fixtures daemon
# and the e2e app, then runs the ignored `demo_take` test as the Windows user "Demo", with TEMP and TMP outside the profile,
# so neither the account's name nor its folder can reach the app. The take goes to tjommie-rs/target/demo-video/<size>/.
# Run it as `pwsh scripts/demo-video-record.ps1 -Size wide` (its own process: the variables it sets end with it).
param([Parameter(Mandatory)][ValidateSet('wide', 'tall')][string]$Size)
$ErrorActionPreference = 'Stop'

function Assert-Exit([string]$What) {
  if ($LASTEXITCODE -ne 0) { throw "$What failed (exit code $LASTEXITCODE)." }
}

$neutral = 'C:\TjommieDemo\temp'
Push-Location (Join-Path $PSScriptRoot '..\tjommie-rs')
try {
  $env:TJOMMIE_IDENTITY = 'e2e'
  # Optimised, so the motion is smooth; debug assertions stay on, which the fixtures daemon requires.
  $env:CARGO_PROFILE_DEV_OPT_LEVEL = '2'
  cargo build -p daemon --bin tjommie-daemon --features provider-fixtures --locked
  Assert-Exit 'Building the fixtures daemon'
  cargo test -p desktop --features test-driver --test demo_video --locked --no-run
  Assert-Exit 'Building the demo test'

  New-Item -ItemType Directory -Force $neutral | Out-Null
  $env:USERNAME = 'Demo'
  $env:TEMP = $neutral
  $env:TMP = $neutral
  $env:TJOMMIE_DEMO_SIZE = $Size
  cargo test -p desktop --features test-driver --test demo_video --locked -- --ignored --nocapture --exact demo_take
  Assert-Exit 'The take'
} finally {
  Pop-Location
}
