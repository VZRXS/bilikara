# SPDX-License-Identifier: Apache-2.0
# Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
# Copied, translated or ported code keeps this notice and NOTICE.

param(
    [Parameter(Mandatory = $true)]
    [string]$Destination
)

$ErrorActionPreference = "Stop"

$repositoryRoot = Split-Path -Parent $PSScriptRoot
$staticRoot = Join-Path $repositoryRoot "static"
$destinationRoot = if ([System.IO.Path]::IsPathRooted($Destination)) {
    [System.IO.Path]::GetFullPath($Destination)
} else {
    [System.IO.Path]::GetFullPath((Join-Path (Get-Location) $Destination))
}
$files = @(
    "accent-palette.css",
    "browse-search.js",
    "catalog-categories.js",
    "catalog-categories.json",
    "browse-search.css",
    "export-download.js",
    "export-guard.js",
    "first-paint.js",
    "gatcha-dice.css",
    "gatcha-dice.js",
    "i18n.json",
    "local-video-files.js",
    "local-videos.js",
    "local-videos.css",
    "ktv-remote.css",
    "ktv-remote.js",
    "ktv-scanner.js",
    "local-video-playback.js",
    "qr-decoder.js",
    "qr-decoder.LICENSE",
    "qr-decoder.README.md",
    "internet-remote-transport.js",
    "qrcode-generator.js",
    "part-selector.js",
    "play-stats.css",
    "play-stats.js",
    "playback-restart.js",
    "playback-sheet-gestures.js",
    "request-input.js",
    "qrcode-generator.LICENSE",
    "remote-access.css",
    "remote-back.js",
    "remote-queue.css",
    "remote-queue.js",
    "remote-transport-client.js",
    "remote-ear-monitor.js",
    "media-output.js",
    "help-text.js",
    "cast-recovery.js",
    "media-output.css",
    "remote.css",
    "remote.html",
    "remote.js",
    "media-list.js",
    "result-pagination.css",
    "result-pagination.js",
    "subtab-swipe.js",
    "tab-motion.js",
    "search-result-media.css",
    "search-result-media.js",
    "request-tabs.css",
    "ui-surfaces.css",
    "song-detail.css",
    "song-detail.js",
    "status-indicators.css",
    "source-status.js",
    "volume-control.css",
    "volume-control.js",
    "zxing-reader.js",
    "zxing-reader.wasm",
    "zxing-reader.LICENSE",
    "zxing-reader.README.md"
)

New-Item -ItemType Directory -Path $destinationRoot -Force | Out-Null
foreach ($file in $files) {
    Copy-Item -LiteralPath (Join-Path $staticRoot $file) -Destination (Join-Path $destinationRoot $file) -Force
}

$sourcePictures = Join-Path $staticRoot "pic"
$destinationPictures = Join-Path $destinationRoot "pic"
New-Item -ItemType Directory -Path $destinationPictures -Force | Out-Null
Get-ChildItem -LiteralPath $sourcePictures -File | Copy-Item -Destination $destinationPictures -Force

Write-Host "Synced the shared bilikara Remote assets to $destinationRoot"
