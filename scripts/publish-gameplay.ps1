$ErrorActionPreference = 'Stop'
Push-Location (Join-Path $PSScriptRoot '..')
try {
    dotnet restore tools/osu-replay-sidecar -r win-x64 --source https://api.nuget.org/v3/index.json --locked-mode
    if ($LASTEXITCODE) { throw 'Gameplay restore failed' }
    # Publish outside the bundle tree so stale DLLs cannot enter the installer.
    $staging = Join-Path $PWD (".tmp/gameplay-" + [guid]::NewGuid())
    dotnet publish tools/osu-replay-sidecar -c Release -r win-x64 --self-contained --no-restore -p:DebugType=None -p:DebugSymbols=false -o $staging
    if ($LASTEXITCODE) { throw 'Gameplay publish failed' }
    if (Get-ChildItem -LiteralPath $staging -File -Recurse -Filter '*.pdb' | Select-Object -First 1) {
        throw 'Gameplay publication contains debug symbols; refusing to bundle it'
    }
    foreach ($file in 'osu-replay-sidecar.exe','osu.Game.Rulesets.Osu.dll','coreclr.dll','LICENCE.osu') {
        if (!(Test-Path -LiteralPath (Join-Path $staging $file) -PathType Leaf)) { throw "Missing $file" }
    }
    $target = Join-Path $PWD 'src-tauri/gameplay'
    $previous = "$staging.previous"
    if (Test-Path -LiteralPath $target) {
        Move-Item -LiteralPath $target -Destination $previous
    }
    try {
        Move-Item -LiteralPath $staging -Destination $target
    } catch {
        if (Test-Path -LiteralPath $previous) { Move-Item -LiteralPath $previous -Destination $target }
        throw
    }
} finally { Pop-Location }
