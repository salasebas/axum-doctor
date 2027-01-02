# Temporary benchmark helpers: describe | snapshot | trace-start | trace-stop | profile-start | profile-stop
param([string]$Mode, [string]$Directory)
$ErrorActionPreference = 'Stop'
$xperf = 'C:\Program Files (x86)\Windows Kits\10\Windows Performance Toolkit\xperf.exe'

switch ($Mode) {
  'describe' {
    "CPU: " + (Get-CimInstance Win32_Processor).Name
    "xperf: " + (Test-Path $xperf)
    "git: " + ((Get-Command git -All).Source -join ', ')
  }
  'snapshot' {
    # The raw counters are 100 ns ticks, averaged over the processors.
    $total = Get-CimInstance Win32_PerfRawData_PerfOS_Processor -Filter "Name='_Total'"
    $scale = [Environment]::ProcessorCount / 1e7
    "user`t{0:F2}" -f ($total.PercentUserTime * $scale)
    "kernel`t{0:F2}" -f ($total.PercentPrivilegedTime * $scale)
    "idle`t{0:F2}" -f ($total.PercentIdleTime * $scale)
  }
  'trace-start' {
    # 0x10 selects process events. Their stop event has the CPU cycles of the process.
    logman start wrc-processes -p Microsoft-Windows-Kernel-Process 0x10 5 -o "$Directory\processes.etl" -ets | Out-Null
    # Only the kernel logger has command lines.
    logman start 'NT Kernel Logger' -p 'Windows Kernel Trace' '(process)' -o "$Directory\commands.etl" -ets | Out-Null
  }
  'trace-stop' {
    logman stop wrc-processes -ets | Out-Null
    logman stop 'NT Kernel Logger' -ets | Out-Null
    Get-WinEvent -Path "$Directory\processes.etl" -Oldest |
      ForEach-Object { $_.ToXml() -replace '\r?\n', ' ' } |
      Set-Content "$Directory\processes.xml"
    (Get-CimInstance Win32_Processor).MaxClockSpeed | Set-Content "$Directory\processes.xml.hz"
    tracerpt "$Directory\commands.etl" -o "$Directory\commands.csv" -of CSV -y | Out-Null
  }
  'profile-start' {
    if (-not (Test-Path $xperf)) { exit 3 }
    & $xperf -on PROC_THREAD+LOADER+PROFILE -f "$Directory\profile.etl" | Out-Null
  }
  'profile-stop' {
    & $xperf -stop | Out-Null
    & $xperf -i "$Directory\profile.etl" -o "$Directory\profile.txt" -a profile -detail
  }
}
