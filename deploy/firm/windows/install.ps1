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
        Write-Output 'Tailscale for Windows was not found in Program Files. If you have not installed it, use the download link in Setup.'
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

    Write-Output "WSL container CLI $version is available. Firm installation is pending."
    exit 0
} catch {
    [Console]::Error.WriteLine($_.Exception.Message)
    exit 1
}
