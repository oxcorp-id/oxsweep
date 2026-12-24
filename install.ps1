# oxsweep installer for Windows.
#   irm https://raw.githubusercontent.com/oxcorp-id/oxsweep/main/install.ps1 | iex
# Env: OXSWEEP_VERSION=v0.1.0 to pin a release.
# Wrapped in a script block so settings do not leak into the caller's session.
& {
    $ErrorActionPreference = 'Stop'
    $ProgressPreference = 'SilentlyContinue'
    [Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12

    $Repo = 'oxcorp-id/oxsweep'
    $Target = 'x86_64-pc-windows-msvc'
    $Headers = @{ 'User-Agent' = 'oxsweep-installer'; 'Accept' = 'application/vnd.github+json' }

    $Tag = $env:OXSWEEP_VERSION
    if (-not $Tag) {
        $Tag = (Invoke-RestMethod -Uri "https://api.github.com/repos/$Repo/releases/latest" -Headers $Headers).tag_name
    }
    if (-not $Tag) { throw "Could not determine the latest release of $Repo." }

    $Archive = "oxsweep-$Target.zip"
    $Base = "https://github.com/$Repo/releases/download/$Tag"
    $Tmp = Join-Path ([IO.Path]::GetTempPath()) ("oxsweep-" + [guid]::NewGuid())
    New-Item -ItemType Directory -Path $Tmp | Out-Null

    try {
        Write-Host "Downloading oxsweep $Tag for $Target"
        $Zip = Join-Path $Tmp $Archive
        $SumFile = "$Zip.sha256"
        Invoke-WebRequest -Uri "$Base/$Archive" -OutFile $Zip -UseBasicParsing
        Invoke-WebRequest -Uri "$Base/$Archive.sha256" -OutFile $SumFile -UseBasicParsing

        $Expected = ((Get-Content $SumFile -Raw).Trim() -split '\s+')[0].ToLowerInvariant()
        $Actual = (Get-FileHash -Path $Zip -Algorithm SHA256).Hash.ToLowerInvariant()
        if ($Expected -ne $Actual) {
            throw "Checksum mismatch for $Archive (expected $Expected, got $Actual)."
        }

        Expand-Archive -Path $Zip -DestinationPath $Tmp -Force
        $Dest = Join-Path $env:USERPROFILE '.local\bin'
        New-Item -ItemType Directory -Force -Path $Dest | Out-Null
        Copy-Item -Path (Join-Path $Tmp 'oxsweep.exe') -Destination $Dest -Force
        Write-Host "Installed oxsweep $Tag to $(Join-Path $Dest 'oxsweep.exe')"

        $UserPath = [Environment]::GetEnvironmentVariable('Path', 'User')
        $Entries = @($UserPath -split ';' | Where-Object { $_ })
        if ($Entries -notcontains $Dest) {
            [Environment]::SetEnvironmentVariable('Path', (($Entries + $Dest) -join ';'), 'User')
            $env:Path = "$env:Path;$Dest"
            Write-Host "Added $Dest to your user PATH. Open a new terminal to use oxsweep everywhere."
        }
    }
    finally {
        Remove-Item -Recurse -Force -Path $Tmp -ErrorAction SilentlyContinue
    }
}
