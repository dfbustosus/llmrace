# Install llmrace on Windows from official GitHub Releases with SHA-256 verification.
#
# Usage:
#   irm https://raw.githubusercontent.com/dfbustosus/llmrace/main/install.ps1 | iex

$ErrorActionPreference = "Stop"

$Repo = "dfbustosus/llmrace"
$Target = "x86_64-pc-windows-msvc"
$InstallDir = if ($env:LLMRACE_INSTALL_DIR) { $env:LLMRACE_INSTALL_DIR } else { Join-Path $HOME ".local\bin" }
$Version = $env:LLMRACE_VERSION

if (-not $Version) {
    $Release = Invoke-RestMethod -Uri "https://api.github.com/repos/$Repo/releases/latest" -Headers @{ "User-Agent" = "llmrace-installer" }
    $Version = $Release.tag_name
}
if (-not $Version.StartsWith("v")) {
    $Version = "v$Version"
}

$Archive = "llmrace-$Version-$Target.zip"
$BaseUrl = "https://github.com/$Repo/releases/download/$Version"
$TempDir = Join-Path ([System.IO.Path]::GetTempPath()) ("llmrace-install-" + [System.Guid]::NewGuid().ToString("N"))
New-Item -ItemType Directory -Path $TempDir -Force | Out-Null

try {
    $ArchivePath = Join-Path $TempDir $Archive
    $ChecksumPath = "$ArchivePath.sha256"

    Write-Host "Downloading llmrace $Version ($Target)..."
    Invoke-WebRequest -Uri "$BaseUrl/$Archive" -OutFile $ArchivePath
    Invoke-WebRequest -Uri "$BaseUrl/$Archive.sha256" -OutFile $ChecksumPath

    $Expected = ((Get-Content $ChecksumPath -Raw).Trim().Split()[0]).ToLowerInvariant()
    $Actual = (Get-FileHash -Path $ArchivePath -Algorithm SHA256).Hash.ToLowerInvariant()
    if ($Expected -ne $Actual) {
        throw "SHA-256 checksum mismatch! Expected $Expected, got $Actual"
    }

    Expand-Archive -Path $ArchivePath -DestinationPath $TempDir -Force
    $BinSrc = Join-Path $TempDir "llmrace-$Version-$Target\bin\llmrace.exe"
    if (-not (Test-Path $BinSrc)) {
        throw "llmrace.exe missing in release archive"
    }

    New-Item -ItemType Directory -Path $InstallDir -Force | Out-Null
    Copy-Item -Path $BinSrc -Destination (Join-Path $InstallDir "llmrace.exe") -Force

    Write-Host "Installed llmrace $Version to $(Join-Path $InstallDir 'llmrace.exe')"
    $UserPath = [Environment]::GetEnvironmentVariable("Path", "User")
    if ($UserPath -notlike "*$InstallDir*") {
        Write-Host "Add $InstallDir to your PATH:"
        Write-Host "  [Environment]::SetEnvironmentVariable('Path', `$env:Path + ';$InstallDir', 'User')"
    }
} finally {
    Remove-Item -Path $TempDir -Recurse -Force -ErrorAction SilentlyContinue
}
