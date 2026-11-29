# Installs doppeldesk for the current user: no administrator rights, nothing outside the user's own folders.
#
#   irm https://raw.githubusercontent.com/Y-Seungmin/doppeldesk/main/install.ps1 | iex
#   & ([scriptblock]::Create((irm https://raw.githubusercontent.com/Y-Seungmin/doppeldesk/main/install.ps1))) -Claude -Skill
#   .\install.ps1 -Zip .\doppeldesk-0.2.1-windows-x64.zip      (a zip already downloaded; its .sha256 beside it)
#   .\install.ps1 -Uninstall
#
# It downloads the release zip and its .sha256 from GitHub, stops unless the two agree, copies the files to
# %LOCALAPPDATA%\Programs\doppeldesk and adds that folder to the user's PATH. It registers doppeldesk with an
# agent only when asked (-Claude, -Codex), and installs the agent skill only when asked (-Skill).
[CmdletBinding()]
param(
    # A release, as "0.2.1" or "v0.2.1". Default: the latest.
    [string]$Version,
    # A release zip on this computer instead of a download. Its .sha256 file must be beside it.
    [string]$Zip,
    [string]$Dir = (Join-Path $env:LOCALAPPDATA 'Programs\doppeldesk'),
    [switch]$Claude,
    [switch]$Codex,
    [switch]$Skill,
    # Leave the user's PATH as it is.
    [switch]$NoPath,
    [switch]$Uninstall
)
# All of it in a scope of its own: run by `irm | iex` it would otherwise leave its settings and functions in the
# person's PowerShell session.
& {
    $ErrorActionPreference = 'Stop'
    $repo = 'Y-Seungmin/doppeldesk'

    # The user's PATH as a list of folders with `folder` in it (`present`) or not: every other entry is kept as it
    # is written (quotes, %VARIABLES%, empty ones), and nothing changes when there is nothing to change. An entry is
    # the folder when it names it after its variables are expanded, in any case, with or without a closing backslash
    # or quotes; a folder whose name only begins the same (...\doppeldesk2) is another folder.
    function Edit-PathList([string]$list, [string]$folder, [bool]$present) {
        $want = $folder.TrimEnd('\')
        $same = { param($e) [Environment]::ExpandEnvironmentVariables($e.Trim().Trim('"')).TrimEnd('\') -ieq $want }
        $parts = @(if ($list) { $list -split ';' })
        $has = @($parts | Where-Object { $_.Trim() -and (& $same $_) }).Count -gt 0
        if ($present) {
            if ($has) { return $list }
            $base = $list.TrimEnd(';')
            if ($base) { return "$base;$folder" }
            return $folder
        }
        if (-not $has) { return $list }
        return (@($parts | Where-Object { -not ($_.Trim() -and (& $same $_)) }) -join ';')
    }

    # Read and written in the registry as it is stored: [Environment]::GetEnvironmentVariable gives the value with
    # its %VARIABLES% expanded, and SetEnvironmentVariable would store that as a plain string, so an entry such as
    # %USERPROFILE%\bin would no longer follow the variable. The kind of value (REG_EXPAND_SZ or REG_SZ) stays.
    # Not setx: it cuts the value at 1024 characters.
    function Set-UserPath([string]$folder, [bool]$present, [string]$key = 'HKCU:\Environment') {
        $k = Get-Item -LiteralPath $key
        $now = [string]$k.GetValue('Path', '', 'DoNotExpandEnvironmentNames')
        $kind = if ($k.GetValueNames() -contains 'Path') { [string]$k.GetValueKind('Path') } else { 'ExpandString' }
        $new = Edit-PathList $now $folder $present
        if ($new -ceq $now) { return }
        New-ItemProperty -LiteralPath $key -Name 'Path' -Value $new -PropertyType $kind -Force | Out-Null
        if ($key -eq 'HKCU:\Environment') {
            # Programs started from now on (by Explorer, a new terminal) read the new PATH: tell them it changed.
            try {
                Add-Type -Namespace Doppeldesk -Name Env -MemberDefinition '[DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern IntPtr SendMessageTimeout(IntPtr h, uint msg, UIntPtr w, string l, uint flags, uint ms, out UIntPtr result);'
                $r = [UIntPtr]::Zero
                [void][Doppeldesk.Env]::SendMessageTimeout([IntPtr]0xffff, 0x1A, [UIntPtr]::Zero, 'Environment', 2, 5000, [ref]$r)
            } catch { Write-Warning "PATH is changed; programs started before a new sign-in may not see it yet ($_)" }
        }
    }

    # A file that is running cannot be written over or deleted, but it can be renamed: it goes aside as
    # <name>.old<.ext> and is deleted by the next install.
    function Move-Aside([string]$path) {
        $old = [IO.Path]::ChangeExtension($path, '.old' + [IO.Path]::GetExtension($path))
        if (Test-Path -LiteralPath $old) { Remove-Item -LiteralPath $old -Force -ErrorAction SilentlyContinue }
        if (Test-Path -LiteralPath $old) { throw "$old is still in use (a doppel started before the last install is still running); close it and run this again" }
        Rename-Item -LiteralPath $path -NewName (Split-Path $old -Leaf)
    }

    if ($Uninstall) {
        if (-not $NoPath) { Set-UserPath $Dir $false }
        if (Test-Path -LiteralPath $Dir) {
            try { Remove-Item -LiteralPath $Dir -Recurse -Force }
            catch { throw "could not remove $Dir (is doppel still running? close the agents that use it, and any 'doppel watch' window): $_" }
        }
        Write-Host "doppeldesk removed from $Dir and from your PATH."
        Write-Host "If you registered it with an agent, remove it there too: claude mcp remove doppeldesk / codex mcp remove doppeldesk"
        Write-Host "The agent skill, if installed: delete the doppeldesk folder in your agent's skills folder."
        return
    }

    $work = Join-Path ([IO.Path]::GetTempPath()) ('doppeldesk-install-' + [Guid]::NewGuid().ToString('N'))
    New-Item -ItemType Directory -Path $work | Out-Null
    try {
        if ($Zip) {
            $zipPath = (Resolve-Path -LiteralPath $Zip).Path
            $sumPath = "$zipPath.sha256"
            if (-not (Test-Path -LiteralPath $sumPath)) { throw "$sumPath is missing: the zip is not installed without its checksum" }
        } else {
            [Net.ServicePointManager]::SecurityProtocol = [Net.ServicePointManager]::SecurityProtocol -bor [Net.SecurityProtocolType]::Tls12
            $api = "https://api.github.com/repos/$repo/releases/" + $(if ($Version) { 'tags/v' + $Version.TrimStart('v') } else { 'latest' })
            $release = Invoke-RestMethod -Uri $api -UseBasicParsing -Headers @{ 'User-Agent' = 'doppeldesk-install' }
            $asset = @($release.assets | Where-Object { $_.name -like 'doppeldesk-*-windows-x64.zip' })[0]
            $sum = @($release.assets | Where-Object { $_.name -like 'doppeldesk-*-windows-x64.zip.sha256' })[0]
            if (-not $asset -or -not $sum) { throw "release $($release.tag_name) has no windows-x64 zip with a .sha256" }
            $zipPath = Join-Path $work $asset.name
            $sumPath = "$zipPath.sha256"
            Write-Host "Downloading $($asset.name) ($($release.tag_name))"
            Invoke-WebRequest -Uri $asset.browser_download_url -OutFile $zipPath -UseBasicParsing
            Invoke-WebRequest -Uri $sum.browser_download_url -OutFile $sumPath -UseBasicParsing
        }

        $want = ((Get-Content -LiteralPath $sumPath -TotalCount 1) -split '\s+')[0].ToLowerInvariant()
        $have = (Get-FileHash -LiteralPath $zipPath -Algorithm SHA256).Hash.ToLowerInvariant()
        if ($want -notmatch '^[0-9a-f]{64}$' -or $want -ne $have) {
            throw "checksum mismatch for $(Split-Path $zipPath -Leaf): the .sha256 file says '$want', the zip is $have. Nothing was installed."
        }
        Write-Host "sha256 ok: $have"

        $out = Join-Path $work 'x'
        Expand-Archive -LiteralPath $zipPath -DestinationPath $out
        $from = @(Get-ChildItem -LiteralPath $out -Directory)[0].FullName
        if (-not (Test-Path -LiteralPath (Join-Path $from 'doppel.exe'))) { throw "the zip holds no doppel.exe" }

        New-Item -ItemType Directory -Path $Dir -Force | Out-Null
        foreach ($f in Get-ChildItem -LiteralPath $from -Recurse -File) {
            $to = Join-Path $Dir $f.FullName.Substring($from.Length + 1)
            New-Item -ItemType Directory -Path (Split-Path $to) -Force | Out-Null
            try { Copy-Item -LiteralPath $f.FullName -Destination $to -Force }
            catch {
                Move-Aside $to
                Copy-Item -LiteralPath $f.FullName -Destination $to -Force
            }
        }
        Get-ChildItem -LiteralPath $Dir -Filter '*.old.*' -File | Remove-Item -Force -ErrorAction SilentlyContinue
        if (-not $NoPath) { Set-UserPath $Dir $true }

        $exe = Join-Path $Dir 'doppel.exe'
        Write-Host "Installed to $Dir$(if (-not $NoPath) { ' (on your PATH in terminals opened from now on)' })."
        if ($Claude) {
            if (Get-Command claude -ErrorAction SilentlyContinue) { & claude mcp add -s user doppeldesk -- $exe mcp }
            else { Write-Warning "claude was not found on PATH; register later with: claude mcp add -s user doppeldesk -- `"$exe`" mcp" }
        }
        if ($Codex) {
            if (Get-Command codex -ErrorAction SilentlyContinue) { & codex mcp add doppeldesk -- $exe mcp }
            else { Write-Warning "codex was not found on PATH; register later with: codex mcp add doppeldesk -- `"$exe`" mcp" }
        }
        if ($Skill) { & $exe skill install }
        if (-not ($Claude -or $Codex)) {
            Write-Host "Register it with your agent, for example: claude mcp add -s user doppeldesk -- `"$exe`" mcp"
        }
        Write-Host "An agent that is already running keeps the old version until it is restarted."
    } finally {
        Remove-Item -LiteralPath $work -Recurse -Force -ErrorAction SilentlyContinue
    }
}
