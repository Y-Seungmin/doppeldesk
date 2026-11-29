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
#
# What it guards against: mistakes (a wrong -Dir, files of yours in it, a zip that is not the release's). Out of
# its scope: another program running as you that arranges or swaps the folder while this runs (links put in
# place, files changed between the look and the copy); a program with your rights could change the files anyway.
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
        # Ordinal, ignoring case as Windows does for paths (-ieq would also ignore characters such as U+00AD).
        $same = { param($e) [string]::Equals([Environment]::ExpandEnvironmentVariables($e.Trim().Trim('"')).TrimEnd('\'), $want, [StringComparison]::OrdinalIgnoreCase) }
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
    # True when PATH was changed.
    function Set-UserPath([string]$folder, [bool]$present, [string]$key = 'HKCU:\Environment') {
        $k = Get-Item -LiteralPath $key
        $now = [string]$k.GetValue('Path', '', 'DoNotExpandEnvironmentNames')
        $kind = if ($k.GetValueNames() -contains 'Path') { [string]$k.GetValueKind('Path') } else { 'ExpandString' }
        $new = Edit-PathList $now $folder $present
        if ($new -ceq $now) { return $false }
        New-ItemProperty -LiteralPath $key -Name 'Path' -Value $new -PropertyType $kind -Force | Out-Null
        if ($key -eq 'HKCU:\Environment') {
            # Programs started from now on (by Explorer, a new terminal) read the new PATH: tell them it changed.
            try {
                Add-Type -Namespace Doppeldesk -Name Env -MemberDefinition '[DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern IntPtr SendMessageTimeout(IntPtr h, uint msg, UIntPtr w, string l, uint flags, uint ms, out UIntPtr result);'
                $r = [UIntPtr]::Zero
                [void][Doppeldesk.Env]::SendMessageTimeout([IntPtr]0xffff, 0x1A, [UIntPtr]::Zero, 'Environment', 2, 5000, [ref]$r)
            } catch { Write-Warning "PATH is changed; programs started before a new sign-in may not see it yet ($_)" }
        }
        return $true
    }

    # The folder holds doppeldesk's files and nothing else: these, the copies an install moved aside while they
    # were in use (<name>.old<.ext>), and the two folders of the skill. What else is there, a folder in place of
    # a file, or a link (junction, symbolic link) anywhere, and the folder is not touched at all: no file of
    # anyone else's can be written over or removed, and nothing outside it can be reached through it.
    $files = @('doppel.exe', 'doppel-guest.exe', 'README.md', 'LICENSE', 'THIRD-PARTY-NOTICES.txt', 'skills\doppeldesk\SKILL.md')
    $folders = @('skills', 'skills\doppeldesk')
    function Get-AsideName([string]$rel) { [IO.Path]::ChangeExtension($rel, '.old' + [IO.Path]::GetExtension($rel)) }
    # Only a program can be in use while it is replaced: only the two programs are ever moved aside.
    $programs = @($files | Where-Object { $_ -like '*.exe' })
    $mayBe = @($files) + @($programs | ForEach-Object { Get-AsideName $_ })
    $isLink = { param($item) [bool]($item.Attributes -band [IO.FileAttributes]::ReparsePoint) }
    # Whether `list` holds `name`: ordinal, ignoring case as Windows does for file names (-contains would also
    # ignore characters such as U+00AD, so 'README.md' with one in it would pass for README.md).
    $holds = { param($list, $name) @($list | Where-Object { [string]::Equals($_, $name, [StringComparison]::OrdinalIgnoreCase) }).Count -gt 0 }

    # What in `dir` is not doppeldesk's (empty when all of it is, or it is not there).
    function Get-Strangers([string]$dir) {
        if (-not (Test-Path -LiteralPath $dir)) { return @() }
        $top = Get-Item -LiteralPath $dir -Force
        if (-not $top.PSIsContainer -or (& $isLink $top)) { return @($dir) }
        $odd = New-Object Collections.ArrayList
        foreach ($sub in @('') + $folders) {
            $here = if ($sub) { Join-Path $dir $sub } else { $dir }
            if (-not (Test-Path -LiteralPath $here)) { continue }
            foreach ($item in Get-ChildItem -LiteralPath $here -Force) {
                $rel = $item.FullName.Substring($dir.TrimEnd('\').Length + 1)
                $ok = if ($item.PSIsContainer) { & $holds $folders $rel } else { & $holds $mayBe $rel }
                if (-not $ok -or (& $isLink $item)) { [void]$odd.Add($rel) }
            }
        }
        return @($odd)
    }

    # Relative to where PowerShell is (not the process's working folder), as a full path.
    # Only a folder on disk: not a registry or other PowerShell drive, and not %VARIABLES%, which PATH would expand
    # into another folder than the one installed to.
    if ($Dir.Contains('%')) { throw "-Dir '$Dir' has a '%' in it; give the folder as it is, without %VARIABLES%" }
    $provider = $null; $drive = $null
    $Dir = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($Dir, [ref]$provider, [ref]$drive)
    if ($provider.Name -ne 'FileSystem') { throw "-Dir must be a folder on disk, not a $($provider.Name) path; nothing was changed" }
    if ($Dir.Contains(';')) { throw "-Dir '$Dir' has a ';' in it, which PATH cannot hold; choose another folder" }
    $strangers = @(Get-Strangers $Dir)
    if ($strangers) {
        throw "$Dir holds what is not doppeldesk's ($($strangers -join ', ')); nothing was changed. Move that out, or choose another folder with -Dir."
    }
    # A folder that is there and not empty is used only when it is an install (doppel.exe in it); one that holds
    # only some of its files is what an uninstall that did not finish left, and only an uninstall takes it.
    $there = (Test-Path -LiteralPath $Dir) -and @(Get-ChildItem -LiteralPath $Dir -Force).Count -gt 0
    $installed = Test-Path -LiteralPath (Join-Path $Dir 'doppel.exe') -PathType Leaf

    if ($Uninstall) {
        if (-not (Test-Path -LiteralPath $Dir)) {
            # Gone already: an uninstall whose PATH change did not work is finished by running it again.
            if ((-not $NoPath) -and (Set-UserPath $Dir $false)) { Write-Host "$Dir was gone already; removed it from your PATH."; return }
            throw "$Dir holds no doppeldesk install; nothing was removed"
        }
        # Only an install, or what an uninstall that did not finish left: one of the programs (or a copy moved
        # aside) is there. A folder with only files by the release's other names (README.md, LICENSE) is the person's.
        $program = @($mayBe | Where-Object { $_ -like '*.exe' } | Where-Object { Test-Path -LiteralPath (Join-Path $Dir $_) -PathType Leaf })
        if (@(Get-ChildItem -LiteralPath $Dir -Force).Count -gt 0 -and -not $program) {
            throw "$Dir holds no doppel.exe or doppel-guest.exe, so it is not taken for an install; nothing was removed"
        }
        try { Remove-Item -LiteralPath $Dir -Recurse -Force }
        catch { throw "could not remove all of $Dir (is doppel still running? close the agents that use it, and any 'doppel watch' window), and PATH was left as it was: $_" }
        $fromPath = (-not $NoPath) -and (Set-UserPath $Dir $false)
        Write-Host "doppeldesk removed from $Dir$(if ($fromPath) { ' and from your PATH' })."
        Write-Host "If you registered it with an agent, remove it there too: claude mcp remove doppeldesk / codex mcp remove doppeldesk"
        Write-Host "The agent skill, if installed: delete the doppeldesk folder in your agent's skills folder."
        return
    }

    if ($there -and -not $installed) {
        throw "$Dir is not empty and holds no doppel.exe (an uninstall that did not finish?); nothing was changed. Run -Uninstall for it, or choose another folder with -Dir."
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

        # The zip holds exactly the files this script knows, each a file: a release with others needs the
        # install.ps1 that came with it.
        $out = Join-Path $work 'x'
        Expand-Archive -LiteralPath $zipPath -DestinationPath $out
        # One folder at the top and nothing beside it.
        $top = @(Get-ChildItem -LiteralPath $out -Force)
        if ($top.Count -ne 1 -or -not $top[0].PSIsContainer) { throw "the zip does not hold one folder at its top ($(@($top | ForEach-Object Name) -join ', ')); nothing was installed" }
        $from = $top[0].FullName
        $inZip = @(if ($from) { Get-ChildItem -LiteralPath $from -Recurse -Force | Where-Object { -not $_.PSIsContainer } | ForEach-Object { $_.FullName.Substring($from.Length + 1) } })
        $missing = @($files | Where-Object { -not ($from -and (Test-Path -LiteralPath (Join-Path $from $_) -PathType Leaf)) })
        $extra = @($inZip | Where-Object { -not (& $holds $files $_) })
        if ($missing -or $extra) {
            throw "the zip does not hold what this installer knows (missing: $($missing -join ', '); not known: $($extra -join ', ')); nothing was installed. Use the install.ps1 of that release."
        }

        New-Item -ItemType Directory -Path $Dir -Force | Out-Null
        # The two programs go in as a pair: each one there is first renamed aside (a doppel that runs can be
        # renamed, not written over), and when either new one cannot be written, both old ones are put back, so
        # doppel.exe and doppel-guest.exe never come from two releases.
        foreach ($rel in $programs) {
            $old = Join-Path $Dir (Get-AsideName $rel)
            if (Test-Path -LiteralPath $old) { Remove-Item -LiteralPath $old -Force -ErrorAction SilentlyContinue }
            if (Test-Path -LiteralPath $old) { throw "$old is still in use (a doppel started before the last install is still running); close it and run this again. Nothing was changed." }
        }
        $aside = New-Object Collections.ArrayList
        try {
            foreach ($rel in $programs) {
                $to = Join-Path $Dir $rel
                if (Test-Path -LiteralPath $to) { Rename-Item -LiteralPath $to -NewName (Split-Path (Get-AsideName $rel) -Leaf); [void]$aside.Add($rel) }
                Copy-Item -LiteralPath (Join-Path $from $rel) -Destination $to -Force
            }
        } catch {
            $err = $_
            $stuck = New-Object Collections.ArrayList
            foreach ($rel in $programs) {
                $to = Join-Path $Dir $rel
                try {
                    if ($aside -contains $rel) {
                        if (Test-Path -LiteralPath $to) { Remove-Item -LiteralPath $to -Force }
                        Rename-Item -LiteralPath (Join-Path $Dir (Get-AsideName $rel)) -NewName $rel
                    } elseif (Test-Path -LiteralPath $to) { Remove-Item -LiteralPath $to -Force }  # new here: ours
                } catch { [void]$stuck.Add("$(Get-AsideName $rel) -> $rel") }
            }
            if ($stuck) { throw "could not write the programs ($err), and could not put the old ones back: rename $($stuck -join ', ')" }
            throw "could not write the programs ($err); the version that was there is back in its place"
        }
        foreach ($rel in @($files | Where-Object { $programs -notcontains $_ })) {
            $to = Join-Path $Dir $rel
            New-Item -ItemType Directory -Path (Split-Path $to) -Force | Out-Null
            Copy-Item -LiteralPath (Join-Path $from $rel) -Destination $to -Force
        }
        # The copies the last install moved aside, now that nothing of theirs runs any more (one that still runs
        # stays until the next install).
        foreach ($rel in $programs) { Remove-Item -LiteralPath (Join-Path $Dir (Get-AsideName $rel)) -Force -ErrorAction SilentlyContinue }
        $onPath = (-not $NoPath) -and (Set-UserPath $Dir $true)

        $exe = Join-Path $Dir 'doppel.exe'
        Write-Host "Installed to $Dir$(if ($onPath) { ' and added to your PATH (terminals opened from now on find it)' })."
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
