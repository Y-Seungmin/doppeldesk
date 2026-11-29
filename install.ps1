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
# Named so that `irm | iex`, which runs this in the person's own session, leaves their variables alone; the
# switches are the short names.
param(
    # A release, as "0.2.1" or "v0.2.1". Default: the latest.
    [Alias('Version')][string]$DoppelVersion,
    # A release zip on this computer instead of a download. Its .sha256 file must be beside it.
    [Alias('Zip')][string]$DoppelZip,
    [Alias('Dir')][string]$DoppelDir = (Join-Path $env:LOCALAPPDATA 'Programs\doppeldesk'),
    [Alias('Claude')][switch]$DoppelClaude,
    [Alias('Codex')][switch]$DoppelCodex,
    [Alias('Skill')][switch]$DoppelSkill,
    # Leave the user's PATH as it is.
    [Alias('NoPath')][switch]$DoppelNoPath,
    [Alias('Uninstall')][switch]$DoppelUninstall
)
# All of it in a scope of its own: run by `irm | iex` it would otherwise leave its settings and functions in the
# person's PowerShell session.
& {
    $ErrorActionPreference = 'Stop'
    $Version, $Zip, $Dir, $Claude, $Codex, $Skill, $NoPath, $Uninstall = $DoppelVersion, $DoppelZip, $DoppelDir, $DoppelClaude, $DoppelCodex, $DoppelSkill, $DoppelNoPath, $DoppelUninstall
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
            # After every entry there is, empty ones too: taking it out again gives back the same text.
            if ($list) { return "$list;$folder" }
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
    function Get-AsideName([string]$path) { [IO.Path]::ChangeExtension($path, '.old' + [IO.Path]::GetExtension($path)) }

    # Copies one file of the release over the installed one. One that is in use is moved aside first, and put
    # back when the copy then fails, so the old one still works.
    function Install-File([string]$from, [string]$to) {
        New-Item -ItemType Directory -Path (Split-Path $to) -Force | Out-Null
        try { Copy-Item -LiteralPath $from -Destination $to -Force; return } catch { if (-not (Test-Path -LiteralPath $to)) { throw } }
        $old = Get-AsideName $to
        if (Test-Path -LiteralPath $old) { Remove-Item -LiteralPath $old -Force -ErrorAction SilentlyContinue }
        if (Test-Path -LiteralPath $old) { throw "$old is still in use (a doppel started before the last install is still running); close it and run this again" }
        Rename-Item -LiteralPath $to -NewName (Split-Path $old -Leaf)
        try { Copy-Item -LiteralPath $from -Destination $to -Force }
        catch {
            Rename-Item -LiteralPath $old -NewName (Split-Path $to -Leaf) -ErrorAction SilentlyContinue
            throw "could not write $to ($_); the version that was there is left as it was"
        }
    }

    # What an install wrote, one path per line relative to the folder: what -Uninstall removes, and nothing else.
    $listName = 'install-files.txt'
    # The files of an install made before that list was kept.
    $known = @('doppel.exe', 'doppel-guest.exe', 'README.md', 'LICENSE', 'THIRD-PARTY-NOTICES.txt', 'skills\doppeldesk\SKILL.md')

    if ($Uninstall) {
        $list = Join-Path $Dir $listName
        if (Test-Path -LiteralPath $list) { $files = @(Get-Content -LiteralPath $list | Where-Object { $_ }) }
        elseif (Test-Path -LiteralPath (Join-Path $Dir 'doppel.exe')) { $files = $known }
        else { throw "$Dir holds no doppeldesk install (no doppel.exe, no $listName); nothing was removed" }
        if (-not $NoPath) { Set-UserPath $Dir $false }
        try {
            foreach ($rel in $files + $listName) {
                foreach ($p in @((Join-Path $Dir $rel), (Get-AsideName (Join-Path $Dir $rel)))) {
                    if (Test-Path -LiteralPath $p -PathType Leaf) { Remove-Item -LiteralPath $p -Force }
                }
            }
        } catch { throw "could not remove everything in $Dir (is doppel still running? close the agents that use it, and any 'doppel watch' window): $_" }
        # Folders left empty go; anything else that is there stays.
        foreach ($d in @(Get-ChildItem -LiteralPath $Dir -Recurse -Directory -ErrorAction SilentlyContinue | Sort-Object { $_.FullName.Length } -Descending) + @(Get-Item -LiteralPath $Dir)) {
            if (-not (Get-ChildItem -LiteralPath $d.FullName -Force)) { Remove-Item -LiteralPath $d.FullName -Force }
        }
        Write-Host "doppeldesk removed from $Dir$(if (-not $NoPath) { ' and from your PATH' })."
        if (Test-Path -LiteralPath $Dir) { Write-Host "$Dir is left: it holds files that were not installed by this script." }
        Write-Host "If you registered it with an agent, remove it there too: claude mcp remove doppeldesk / codex mcp remove doppeldesk"
        Write-Host "The agent skill, if installed: delete the doppeldesk folder in your agent's skills folder."
        return
    }

    $work = Join-Path ([IO.Path]::GetTempPath()) ('doppeldesk-install-' + [Guid]::NewGuid().ToString('N'))
    New-Item -ItemType Directory -Path $work | Out-Null
    $tls = [Net.ServicePointManager]::SecurityProtocol
    try {
        if ($Zip) {
            $given = (Resolve-Path -LiteralPath $Zip).Path
            if (-not (Test-Path -LiteralPath "$given.sha256")) { throw "$given.sha256 is missing: the zip is not installed without its checksum" }
            # A copy of its own: what is checked is what is unpacked, whatever happens to the file given meanwhile.
            $zipPath = Join-Path $work (Split-Path $given -Leaf)
            Copy-Item -LiteralPath $given -Destination $zipPath
            Copy-Item -LiteralPath "$given.sha256" -Destination "$zipPath.sha256"
        } else {
            [Net.ServicePointManager]::SecurityProtocol = $tls -bor [Net.SecurityProtocolType]::Tls12
            $api = "https://api.github.com/repos/$repo/releases/" + $(if ($Version) { 'tags/v' + $Version.TrimStart('v') } else { 'latest' })
            $release = Invoke-RestMethod -Uri $api -UseBasicParsing -Headers @{ 'User-Agent' = 'doppeldesk-install' }
            $asset = @($release.assets | Where-Object { $_.name -like 'doppeldesk-*-windows-x64.zip' })[0]
            # The checksum of that zip, by its name.
            $sum = if ($asset) { @($release.assets | Where-Object { $_.name -eq "$($asset.name).sha256" })[0] }
            if (-not $asset -or -not $sum) { throw "release $($release.tag_name) has no windows-x64 zip with its .sha256" }
            $zipPath = Join-Path $work $asset.name
            Write-Host "Downloading $($asset.name) ($($release.tag_name))"
            Invoke-WebRequest -Uri $asset.browser_download_url -OutFile $zipPath -UseBasicParsing
            Invoke-WebRequest -Uri $sum.browser_download_url -OutFile "$zipPath.sha256" -UseBasicParsing
        }

        $want = ((Get-Content -LiteralPath "$zipPath.sha256" -TotalCount 1) -split '\s+')[0].ToLowerInvariant()
        $have = (Get-FileHash -LiteralPath $zipPath -Algorithm SHA256).Hash.ToLowerInvariant()
        if ($want -notmatch '^[0-9a-f]{64}$' -or $want -ne $have) {
            throw "checksum mismatch for $(Split-Path $zipPath -Leaf): the .sha256 file says '$want', the zip is $have. Nothing was installed."
        }
        Write-Host "sha256 ok: $have"

        $out = Join-Path $work 'x'
        Expand-Archive -LiteralPath $zipPath -DestinationPath $out
        $from = @(Get-ChildItem -LiteralPath $out -Directory)[0].FullName
        foreach ($need in 'doppel.exe', 'doppel-guest.exe') {
            if (-not $from -or -not (Test-Path -LiteralPath (Join-Path $from $need))) { throw "the zip holds no $need; nothing was installed" }
        }

        $files = @(Get-ChildItem -LiteralPath $from -Recurse -File | ForEach-Object { $_.FullName.Substring($from.Length + 1) })
        New-Item -ItemType Directory -Path $Dir -Force | Out-Null
        foreach ($rel in $files) { Install-File (Join-Path $from $rel) (Join-Path $Dir $rel) }
        # What the last install moved aside, of these files only.
        foreach ($rel in $files) { Remove-Item -LiteralPath (Get-AsideName (Join-Path $Dir $rel)) -Force -ErrorAction SilentlyContinue }
        Set-Content -LiteralPath (Join-Path $Dir $listName) -Value $files -Encoding ASCII
        if (-not $NoPath) { Set-UserPath $Dir $true }

        $exe = Join-Path $Dir 'doppel.exe'
        Write-Host "Installed to $Dir$(if (-not $NoPath) { ' (on your PATH in terminals opened from now on)' })."
        $failed = New-Object Collections.ArrayList
        $register = { param($name, $cmd)
            if (-not (Get-Command $name -ErrorAction SilentlyContinue)) {
                Write-Warning "$name was not found on PATH; register later with: $name $($cmd -join ' ')"
                return
            }
            & $name @cmd
            if ($LASTEXITCODE -ne 0) { [void]$failed.Add("$name $($cmd -join ' ') (exit code $LASTEXITCODE)") }
        }
        if ($Claude) { & $register 'claude' @('mcp', 'add', '-s', 'user', 'doppeldesk', '--', $exe, 'mcp') }
        if ($Codex) { & $register 'codex' @('mcp', 'add', 'doppeldesk', '--', $exe, 'mcp') }
        if ($Skill) {
            & $exe skill install
            if ($LASTEXITCODE -ne 0) { [void]$failed.Add("doppel skill install (exit code $LASTEXITCODE)") }
        }
        if (-not ($Claude -or $Codex)) {
            Write-Host "Register it with your agent, for example: claude mcp add -s user doppeldesk -- `"$exe`" mcp"
        }
        Write-Host "An agent that is already running keeps the old version until it is restarted."
        if ($failed) { throw "installed, but this did not work: $($failed -join '; ')" }
    } finally {
        [Net.ServicePointManager]::SecurityProtocol = $tls
        Remove-Item -LiteralPath $work -Recurse -Force -ErrorAction SilentlyContinue
    }
}
