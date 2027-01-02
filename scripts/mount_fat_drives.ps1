# SPDX-License-Identifier: Apache-2.0
# Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
# Copied, translated or ported code keeps this notice and NOTICE.

# Mounts two small images as a FAT32 and an exFAT drive, the formats of USB
# drives, and names their roots in BILIKARA_TEST_FAT_DRIVES. Needs an
# administrator. For a throwaway machine: nothing is detached again.
param([Parameter(Mandatory)][string]$Directory)
$ErrorActionPreference = 'Stop'
New-Item -ItemType Directory -Path $Directory | Out-Null
$used = (Get-PSDrive -PSProvider FileSystem).Name
$letters = @('R', 'S', 'T', 'U', 'V', 'W' | Where-Object { $_ -notin $used })
$roots = foreach ($format in 'fat32', 'exfat') {
  $letter, $letters = $letters
  if (-not $letter) { throw 'No free drive letter' }
  $image = Join-Path $Directory "$format.vhdx"
  $commands = Join-Path $Directory "$format.txt"
  @(
    "create vdisk file=`"$image`" maximum=256 type=expandable"
    "select vdisk file=`"$image`""
    'attach vdisk'
    'create partition primary'
    "format fs=$format quick label=KARAOKE"
    "assign letter=$letter"
  ) | Set-Content -Encoding ascii -LiteralPath $commands
  diskpart /s $commands | Out-Host
  if ($LASTEXITCODE -ne 0) { throw "diskpart failed for $format" }
  $found = (Get-Volume -DriveLetter $letter).FileSystem
  if ($found -ne $format) { throw "Expected $format, found $found" }
  "${letter}:\"
}
$value = $roots -join ';'
Write-Host "Drives: $value"
if ($env:GITHUB_ENV) { "BILIKARA_TEST_FAT_DRIVES=$value" | Add-Content -Encoding utf8 -LiteralPath $env:GITHUB_ENV }
