# Build an unsigned prerequisite launcher for local qualification.
[CmdletBinding()]
param([Parameter(Mandatory)][string]$OutputDirectory, [switch]$SyntheticPilot)

$ErrorActionPreference = 'Stop'
$repo = (Resolve-Path -LiteralPath (Join-Path $PSScriptRoot '..\..\..')).Path
$output = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($OutputDirectory)
$previousRustflags = $env:CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_RUSTFLAGS
$exe = Join-Path $output 'LinchpinSetup.exe'
if (Test-Path -LiteralPath $exe) { throw 'Choose a fresh output directory. The previous launcher was preserved.' }
if ($env:OS -ne 'Windows_NT') { throw 'Build the launcher on Windows with the Rust MSVC toolchain.' }

Push-Location -LiteralPath $repo
try {
    $target = 'x86_64-pc-windows-msvc'
    $platform = [Runtime.InteropServices.RuntimeInformation]::OSArchitecture
    if ($platform -ne [Runtime.InteropServices.Architecture]::X64) { throw 'This pilot build targets x64 Windows.' }
    $metadataJson = & cargo metadata --locked --no-deps --format-version 1
    if ($LASTEXITCODE -ne 0) { throw 'Cargo could not resolve the workspace.' }
    $metadata = $metadataJson | ConvertFrom-Json
    $featureArgs = @()
    if ($SyntheticPilot) { $featureArgs = @('--features', 'windows-pilot') }
    $env:CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_RUSTFLAGS = '-C target-feature=+crt-static'
    & cargo build --locked --release --target $target -p linchpin-firm-setup --bin linchpin-bootstrap @featureArgs
    if ($LASTEXITCODE -ne 0) { throw 'The Windows launcher build failed.' }
    $source = Join-Path $metadata.target_directory "$target\release\linchpin-bootstrap.exe"
    New-Item -ItemType Directory -Path $output -Force | Out-Null
    [IO.File]::Copy($source, $exe, $false)
    $artifact = Get-Item -LiteralPath $exe
    [PSCustomObject]@{
        Path = $artifact.FullName
        Bytes = $artifact.Length
        PilotSizeTargetMet = $artifact.Length -le 15MB
        SHA256 = (Get-FileHash -LiteralPath $exe -Algorithm SHA256).Hash
        Scope = if ($SyntheticPilot) { 'Unsigned synthetic pilot launcher' } else { 'Unsigned prerequisite preview' }
    }
} finally {
    $env:CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_RUSTFLAGS = $previousRustflags
    Pop-Location
}
