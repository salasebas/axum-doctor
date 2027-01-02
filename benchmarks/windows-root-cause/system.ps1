# Temporary benchmark helpers: describe | snapshot | cpu <cargo> <trivial>
param([string]$Mode, [string]$Cargo, [string]$Trivial)
$ErrorActionPreference = 'Stop'

function Show([string]$Name, [scriptblock]$Read) {
  try { "== ${Name}: " + ((& $Read | Out-String).Trim() -replace '\s*\r?\n\s*', ' | ') }
  catch { "== ${Name}: unavailable ($($_.Exception.Message))" }
}

switch ($Mode) {
  'describe' {
    Show 'CPU' { (Get-CimInstance Win32_Processor).Name }
    Show 'Defender' {
      Get-MpComputerStatus | Format-List AMRunningMode, RealTimeProtectionEnabled,
        OnAccessProtectionEnabled, BehaviorMonitorEnabled, IoavProtectionEnabled
    }
    Show 'Defender exclusions' { (Get-MpPreference).ExclusionPath }
    Show 'Filter drivers' { fltmc filters }
    Show 'Virtualization-based security' {
      Get-CimInstance -Namespace root\Microsoft\Windows\DeviceGuard Win32_DeviceGuard |
        Format-List VirtualizationBasedSecurityStatus, SecurityServicesRunning,
          CodeIntegrityPolicyEnforcementStatus, UsermodeCodeIntegrityPolicyEnforcementStatus
    }
    Show 'Volumes' {
      Get-Volume | Where-Object DriveLetter |
        Format-Table DriveLetter, FileSystemType, Size -HideTableHeaders
    }
    Show 'TEMP' { $env:TEMP }
  }
  'snapshot' {
    # The raw counters are 100 ns ticks, averaged over the processors.
    $total = Get-CimInstance Win32_PerfRawData_PerfOS_Processor -Filter "Name='_Total'"
    $scale = [Environment]::ProcessorCount / 1e7
    "user`t{0:F2}" -f ($total.PercentUserTime * $scale)
    "kernel`t{0:F2}" -f ($total.PercentPrivilegedTime * $scale)
    "idle`t{0:F2}" -f ($total.PercentIdleTime * $scale)
    Get-Process | Where-Object { $_.Id -ne $PID -and $_.Name -ne 'Idle' } |
      Group-Object Name | ForEach-Object {
        # Protected processes have no readable CPU time, which counts as zero.
        $seconds = 0.0
        foreach ($process in $_.Group) { $seconds += [double]$process.CPU }
        "{0}`t{1:F2}" -f $_.Name, $seconds
      }
  }
  'cpu' {
    "program`twall ms`tuser ms`tkernel ms"
    $runs = 100
    foreach ($case in @(
        @('trivial', $Trivial, ''),
        @('cargo --version', $Cargo, '--version'),
        @('cargo metadata --no-deps of this repo', $Cargo, 'metadata --no-deps --format-version=1'))) {
      $user = 0.0
      $kernel = 0.0
      $clock = [Diagnostics.Stopwatch]::StartNew()
      for ($i = 0; $i -lt $runs; $i++) {
        $start = [Diagnostics.ProcessStartInfo]::new($case[1], $case[2])
        $start.RedirectStandardOutput = $true
        $start.UseShellExecute = $false
        $process = [Diagnostics.Process]::Start($start)
        [void]$process.StandardOutput.ReadToEnd()
        $process.WaitForExit()
        $user += $process.UserProcessorTime.TotalMilliseconds
        $kernel += $process.PrivilegedProcessorTime.TotalMilliseconds
        $process.Dispose()
      }
      "{0}`t{1:F2}`t{2:F2}`t{3:F2}" -f $case[0], ($clock.Elapsed.TotalMilliseconds / $runs),
        ($user / $runs), ($kernel / $runs)
    }
  }
}
