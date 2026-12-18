# WSL container prerequisite check. This command does not provision a firm.
[CmdletBinding()]
param([switch]$Install)

$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
try {
    if ($Install) { throw 'Firm installation through WSL containers is unavailable in this build.' }
    $os = Get-ItemProperty -LiteralPath 'HKLM:\SOFTWARE\Microsoft\Windows NT\CurrentVersion'
    if ([int]$os.CurrentBuildNumber -lt 22000 -or $os.EditionID -notin @('Professional', 'Enterprise')) {
        throw 'This preview requires Windows 11 Pro or Enterprise.'
    }

    if ([Runtime.InteropServices.RuntimeInformation]::OSArchitecture -ne [Runtime.InteropServices.Architecture]::X64) {
        Write-Output 'This installer currently supports x64 Windows.'
        exit 11
    }
    $programFiles = if ([Environment]::Is64BitProcess) {
        [Environment]::GetFolderPath([Environment+SpecialFolder]::ProgramFiles)
    } else {
        $env:ProgramW6432
    }
    if ([string]::IsNullOrEmpty($programFiles)) { throw 'Native Program Files could not be located.' }
    $tailscale = Join-Path $programFiles 'Tailscale\tailscale.exe'
    if (Test-Path -LiteralPath $tailscale -PathType Leaf) {
        Write-Output 'Tailscale for Windows is installed. Open it from Start and sign in to your firm''s network.'
    } else {
        Write-Output 'Tailscale for Windows was not found in Program Files. Install it from the download link in Setup, sign in, then check again.'
        exit 8
    }
    Write-Output 'Checking the WSL container CLI...'
    $wslc = Join-Path $programFiles 'WSL\wslc.exe'
    if (-not (Test-Path -LiteralPath $wslc -PathType Leaf)) {
        Write-Output 'WSL container CLI was not found. Install or update WSL (2.9.3 or later), then check again.'
        exit 6
    }

    $info = [Diagnostics.ProcessStartInfo]::new()
    $info.FileName = $wslc
    $info.Arguments = 'version'
    $info.UseShellExecute = $false
    $info.CreateNoWindow = $true
    $info.RedirectStandardOutput = $true
    $process = [Diagnostics.Process]::new()
    $process.StartInfo = $info
    if (-not $process.Start()) { throw 'Could not start the WSL container CLI.' }
    $buffer = [char[]]::new(256)
    $read = $process.StandardOutput.ReadBlockAsync($buffer, 0, $buffer.Length)
    if (-not $read.Wait(5000) -or $read.Result -eq $buffer.Length -or -not $process.WaitForExit(1000)) {
        if (-not $process.HasExited) { $process.Kill() }
        throw 'The WSL container CLI did not answer within the time limit.'
    }
    $reported = [string]::new($buffer, 0, $read.Result).Trim()
    $exitCode = $process.ExitCode
    $process.Dispose()
    if ($exitCode -ne 0 -or $reported -notmatch '^wslc\s+(\d+\.\d+\.\d+(?:\.\d+)?)$') {
        throw 'Could not read the WSL container CLI version.'
    }
    $version = [version]$Matches[1]
    if ($version -lt [version]'2.9.3') {
        Write-Output 'Update WSL to version 2.9.3 or later, then check again.'
        exit 7
    }

    Write-Output "WSL container CLI $version is available."
    Write-Output 'Checking that the WSL container engine answers a bounded query...'
    $engine = [Diagnostics.ProcessStartInfo]::new()
    $engine.FileName = $wslc
    $engine.Arguments = 'container list'
    $engine.UseShellExecute = $false
    $engine.CreateNoWindow = $true
    $engine.RedirectStandardOutput = $true
    $engine.RedirectStandardError = $true
    $engineProcess = [Diagnostics.Process]::new()
    $engineProcess.StartInfo = $engine
    if (-not $engineProcess.Start()) {
        Write-Output 'The WSL container engine did not start. Restart WSL and check again.'
        exit 9
    }
    $engineOutput = $engineProcess.StandardOutput.BaseStream.CopyToAsync([IO.Stream]::Null)
    $engineError = $engineProcess.StandardError.BaseStream.CopyToAsync([IO.Stream]::Null)
    $answered = $engineProcess.WaitForExit(15000)
    if (-not $answered -and -not $engineProcess.HasExited) { $engineProcess.Kill() }
    $drained = $engineOutput.Wait(1000) -and $engineError.Wait(1000)
    if (-not $answered -or -not $drained) {
        $engineProcess.Dispose()
        Write-Output 'The WSL container engine did not answer within the time limit. Restart WSL and check again.'
        exit 9
    }
    $exitCode = $engineProcess.ExitCode
    $engineProcess.Dispose()
    if ($exitCode -ne 0) {
        Write-Output 'The WSL container engine reported an error. Restart WSL and check again.'
        exit 9
    }

    $probeRoot = Join-Path ([Environment]::GetFolderPath([Environment+SpecialFolder]::LocalApplicationData)) 'LinchpinWindowsPilot'
    Write-Output "Checking that Setup can create, read and delete a probe file in $probeRoot. The probe is deleted before Setup finishes."
    $probe = Join-Path $probeRoot ('setup-probe-{0}.tmp' -f [Guid]::NewGuid().ToString('N'))
    try {
        New-Item -ItemType Directory -Path $probeRoot -Force | Out-Null
        [IO.File]::WriteAllBytes($probe, [Text.Encoding]::UTF8.GetBytes('linchpin-setup-probe'))
        $readBack = [Text.Encoding]::UTF8.GetString([IO.File]::ReadAllBytes($probe))
        if ($readBack -ne 'linchpin-setup-probe') { throw 'The probe file did not read back the bytes that were written.' }
        Remove-Item -LiteralPath $probe -Force
        if (Test-Path -LiteralPath $probe) { throw 'The probe file could not be deleted.' }
    } catch {
        Remove-Item -LiteralPath $probe -Force -ErrorAction SilentlyContinue
        Write-Output "Setup could not create, read and delete a probe file in $probeRoot. Check that your Windows account can write to this folder."
        exit 10
    }

    Write-Output 'Windows prerequisites are satisfied. Firm installation is pending.'
    exit 0
} catch {
    [Console]::Error.WriteLine($_.Exception.Message)
    exit 1
}
