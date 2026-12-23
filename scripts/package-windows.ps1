# Build dist/dunnock-LABEL-windows-x86_64.zip: Dunnock.exe (icon and version
# resource, static C runtime) next to its roms folder.
# Usage: scripts/package-windows.ps1 [LABEL]   (default: the version in Cargo.toml)
param([string]$Label)
$ErrorActionPreference = 'Stop'
Set-Location (Join-Path $PSScriptRoot '..')
New-Item -ItemType Directory -Force target/packaging, dist | Out-Null
$version = (cargo metadata --no-deps --format-version 1 | ConvertFrom-Json).packages[0].version
if ($LASTEXITCODE -ne 0) { throw 'cargo metadata failed' }
if (-not $Label) { $Label = $version }
$icon = (Resolve-Path packaging/icon.ico).Path.Replace('\', '/')
$resource = Join-Path (Get-Location) 'target/packaging/dunnock.res'
$rc = @"
1 ICON "$icon"
1 VERSIONINFO
FILEVERSION $($version.Replace('.',',')),0
PRODUCTVERSION $($version.Replace('.',',')),0
BEGIN
  BLOCK "StringFileInfo"
  BEGIN
    BLOCK "040904B0"
    BEGIN
      VALUE "FileDescription", "Dunnock\0"
      VALUE "ProductName", "Dunnock\0"
      VALUE "FileVersion", "$version\0"
    END
  END
  BLOCK "VarFileInfo"
  BEGIN
    VALUE "Translation", 0x409, 1200
  END
END
"@
Set-Content target/packaging/dunnock.rc $rc -Encoding ascii
$rcTool = Get-Command rc.exe -ErrorAction SilentlyContinue
if ($rcTool) { $compiler = $rcTool.Source } else {
  $compiler = Get-ChildItem "${env:ProgramFiles(x86)}/Windows Kits/10/bin/*/x64/rc.exe" | Sort-Object FullName -Descending | Select-Object -First 1 -ExpandProperty FullName
}
if (-not $compiler) { throw 'Windows SDK rc.exe is required (Visual Studio C++ build tools).' }
& $compiler /nologo "/fo$resource" target/packaging/dunnock.rc
if ($LASTEXITCODE -ne 0) { throw 'Windows resource compilation failed' }
# Statically link the MSVC runtime so the EXE needs no VC redistributable.
$previousFlags = $env:RUSTFLAGS
$previousEncodedFlags = $env:CARGO_ENCODED_RUSTFLAGS
try {
  $flags = @()
  if ($previousEncodedFlags) { $flags += $previousEncodedFlags.Split([char]31) }
  elseif ($previousFlags) { $flags += $previousFlags.Split(' ', [System.StringSplitOptions]::RemoveEmptyEntries) }
  $flags += @('-C', 'target-feature=+crt-static', '-C', "link-arg=$resource")
  $env:CARGO_ENCODED_RUSTFLAGS = $flags -join [char]31
  cargo build --locked --release --target x86_64-pc-windows-msvc --bin dunnock
  if ($LASTEXITCODE -ne 0) { throw 'Windows release build failed' }
} finally { $env:RUSTFLAGS = $previousFlags; $env:CARGO_ENCODED_RUSTFLAGS = $previousEncodedFlags }
# The app folder: Dunnock.exe finds roms\ next to itself.
$dir = "target/packaging/Dunnock"
if (Test-Path $dir) { Remove-Item -Recurse -Force $dir }
New-Item -ItemType Directory -Force $dir | Out-Null
Copy-Item target/x86_64-pc-windows-msvc/release/dunnock.exe "$dir/Dunnock.exe"
Copy-Item -Recurse roms "$dir/roms"
Copy-Item README.md "$dir/README.md"
$zip = "dist/dunnock-$Label-windows-x86_64.zip"
if (Test-Path $zip) { Remove-Item -Force $zip }
Compress-Archive -Path $dir -DestinationPath $zip
Write-Host "Built $zip"
