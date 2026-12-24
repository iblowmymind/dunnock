# Check that a release dunnock.exe opens no console window, and still prints to
# a file, a pipe and the terminal it is started from.
# Usage: scripts/check-windows-program.ps1 [EXE]
param([string]$Exe = 'target/release/dunnock.exe')
$ErrorActionPreference = 'Stop'
$Exe = (Resolve-Path $Exe).Path
$expected = 'TM702'

# The subsystem in the PE header: 2 has windows of its own, 3 gets a console.
$bytes = [IO.File]::ReadAllBytes($Exe)
$subsystem = [BitConverter]::ToUInt16($bytes, [BitConverter]::ToInt32($bytes, 0x3c) + 0x5c)
if ($subsystem -ne 2) { throw "$Exe has subsystem $subsystem, not 2" }

function Check([string]$Where, [string]$Text) {
  if (-not $Text.Contains($expected)) { throw "nothing printed to $Where`: '$Text'" }
  Write-Host "Prints to $Where"
}
$temp = Join-Path ([IO.Path]::GetTempPath()) "dunnock-check-$PID"
New-Item -ItemType Directory $temp | Out-Null
try {
  $file = Join-Path $temp 'file.txt'
  Start-Process $Exe '--list-disk-types' -RedirectStandardOutput $file -Wait
  Check 'a file' (Get-Content -Raw $file)
  Check 'a pipe' (& $Exe --list-disk-types | Out-String)

  # A terminal of its own, whose screen the script in it reads back.
  $screen = Join-Path $temp 'screen.txt'
  $script = Join-Path $temp 'terminal.ps1'
  Set-Content $script @"
`$p = Start-Process '$Exe' '--list-disk-types' -NoNewWindow -PassThru
`$p.WaitForExit(30000) | Out-Null
`$ui = `$Host.UI.RawUI
`$all = [System.Management.Automation.Host.Rectangle]::new(0, 0, `$ui.BufferSize.Width - 1, [Math]::Min(`$ui.BufferSize.Height, 300) - 1)
`$cells = `$ui.GetBufferContents(`$all)
`$text = -join (`$cells | ForEach-Object { `$_.Character })
Set-Content '$screen' `$text
"@
  $terminal = Start-Process powershell "-NoProfile -ExecutionPolicy Bypass -File `"$script`"" -WindowStyle Hidden -PassThru
  if (-not $terminal.WaitForExit(90000)) { $terminal.Kill(); throw 'the terminal did not finish' }
  Check 'its terminal' (Get-Content -Raw $screen)
} finally { Remove-Item -Recurse -Force $temp }
