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
    # the folder when it names it as written, in any case, with or without a closing backslash or quotes; a folder
    # whose name only begins the same (...\doppeldesk2) is another folder. An entry with a %VARIABLE% in it is never
    # the folder (this script writes the folder's full path, which has no '%'), so it is never taken out: expanded
    # with the variables of this PowerShell, which may differ from the user's, it could name another folder.
    function Edit-PathList([string]$list, [string]$folder, [bool]$present) {
        $want = $folder.TrimEnd('\')
        # Ordinal, ignoring case as Windows does for paths (-ieq would also ignore characters such as U+00AD).
        $same = { param($e) [string]::Equals($e.Trim().Trim('"').TrimEnd('\'), $want, [StringComparison]::OrdinalIgnoreCase) }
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
    # True when PATH was changed ('untold' when it was, but Windows did not confirm telling the programs that run).
    function Set-UserPath([string]$folder, [bool]$present, [string]$key = 'HKCU:\Environment') {
        $k = Get-Item -LiteralPath $key
        $now = [string]$k.GetValue('Path', '', 'DoNotExpandEnvironmentNames')
        $kind = if ($k.GetValueNames() -contains 'Path') { [string]$k.GetValueKind('Path') } else { 'ExpandString' }
        $new = Edit-PathList $now $folder $present
        if ($new -ceq $now) { return $false }
        New-ItemProperty -LiteralPath $key -Name 'Path' -Value $new -PropertyType $kind -Force | Out-Null
        if ($key -eq 'HKCU:\Environment') {
            # Programs started from now on (by Explorer, a new terminal) read the new PATH: tell them it changed.
            # SendMessageTimeout gives 0 when it failed or a window did not answer in time.
            $told = try {
                # Once per PowerShell session: a second Add-Type of this name with another definition would fail.
                if (-not ('Doppeldesk.Env' -as [type])) { Add-Type -Namespace Doppeldesk -Name Env -MemberDefinition '[DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern IntPtr SendMessageTimeout(IntPtr h, uint msg, UIntPtr w, string l, uint flags, uint ms, out UIntPtr result);' }
                $r = [UIntPtr]::Zero
                [Doppeldesk.Env]::SendMessageTimeout([IntPtr]0xffff, 0x1A, [UIntPtr]::Zero, 'Environment', 2, 5000, [ref]$r) -ne [IntPtr]::Zero
            } catch { $false }
            if (-not $told) {
                Write-Warning "PATH is changed, but Windows did not confirm telling the programs that run: a terminal opened from Explorer may not find doppel until you sign in again"
                return 'untold'
            }
        }
        return $true
    }

    # The folder holds doppeldesk's files and nothing else: the release's files, the copies an install makes of
    # its two programs while it replaces them (<name>.old<.ext> moved aside, <name>.new<.ext> written before going
    # in), the two folders of the skill, and the mark (.doppeldesk, an empty file the zip does not have) that says
    # the folder is doppeldesk's. What else is there, a folder in place of a file, or a link (junction, symbolic
    # link) anywhere, and the folder is not touched at all: no file of anyone else's can be written over or
    # removed, and nothing outside it can be reached through it. A name counts as the release spells it, case and
    # all: a folder may tell case apart (SKILLS beside skills).
    $files = @('doppel.exe', 'doppel-guest.exe', 'README.md', 'LICENSE', 'THIRD-PARTY-NOTICES.txt', 'skills\doppeldesk\SKILL.md')
    $folders = @('skills', 'skills\doppeldesk')
    $main, $helper = 'doppel.exe', 'doppel-guest.exe'
    $programs = @($main, $helper)
    $docs = @($files | Where-Object { $programs -notcontains $_ })
    function Get-AsideName([string]$rel, [string]$as = 'old') { [IO.Path]::ChangeExtension($rel, ".$as" + [IO.Path]::GetExtension($rel)) }
    $copies = @($programs | ForEach-Object { Get-AsideName $_; Get-AsideName $_ 'new' })
    $mark = '.doppeldesk'
    $mayBe = @($files) + $copies + $mark
    $isLink = { param($item) [bool]($item.Attributes -band [IO.FileAttributes]::ReparsePoint) }
    # Whether `list` holds `name`: ordinal, case and all (-contains would ignore case, and characters such as
    # U+00AD, so 'README.md' with one in it would pass for README.md).
    $holds = { param($list, $name) @($list | Where-Object { [string]::Equals($_, $name, [StringComparison]::Ordinal) }).Count -gt 0 }

    # What is done to the folder, each operation by itself (install_test.ps1 puts its own in their place to make one
    # fail where a check wants it to), and written down once done: a run that stops says what it did, in order.
    $did = New-Object Collections.ArrayList
    function Get-DirEntries([string]$path) { Get-ChildItem -LiteralPath $path -Force }
    function Copy-InstallFile([string]$from, [string]$to) { Copy-Item -LiteralPath $from -Destination $to -Force; [void]$did.Add("wrote $to") }
    function Move-InstallFile([string]$path, [string]$name) { Rename-Item -LiteralPath $path -NewName $name; [void]$did.Add("renamed $path to $name") }
    function Remove-InstallFile([string]$path) { Remove-Item -LiteralPath $path -Force; [void]$did.Add("removed $path") }
    # An empty folder only, nothing recursive; one marked read-only too (as Remove-Item -Force takes a read-only file).
    function Remove-InstallDir([string]$path) {
        $d = New-Object IO.DirectoryInfo $path
        if ($d.Attributes -band [IO.FileAttributes]::ReadOnly) { $d.Attributes = $d.Attributes -bxor [IO.FileAttributes]::ReadOnly }
        $d.Delete()
        [void]$did.Add("removed the folder $path")
    }
    # A step that failed: which, why, what this run did, and what to do.
    $stop = { param($step, $err, $then) throw "$step failed: $err. This run: $(if ($did.Count) { $did -join '; ' } else { 'changed nothing' }).$(if ($then) { " $then" })" }

    # The first thing in `dir` that is not doppeldesk's (nothing when all of it is, or it is not there). The folder
    # and the folders under it, as they are on disk, one after the other; a link is not looked into, and once
    # something is found nothing more is. A .doppeldesk with something in it is not the mark: it is the person's.
    function Get-Strangers([string]$dir) {
        if (-not (Test-Path -LiteralPath $dir)) { return @() }
        $top = Get-Item -LiteralPath $dir -Force
        if (-not $top.PSIsContainer -or (& $isLink $top)) { return @($dir) }
        $root = $top.FullName.TrimEnd('\')
        $next = New-Object Collections.Queue
        $next.Enqueue($top.FullName)
        while ($next.Count) {
            foreach ($item in @(Get-DirEntries $next.Dequeue())) {
                $rel = $item.FullName.Substring($root.Length + 1)
                $known = if ($item.PSIsContainer) { $folders } else { $mayBe }
                if ((& $isLink $item) -or -not (& $holds $known $rel) -or ($rel -ceq $mark -and $item.Length)) { return @($rel) }
                if ($item.PSIsContainer) { $next.Enqueue($item.FullName) }
            }
        }
        return @()
    }

    # Relative to where PowerShell is (not the process's working folder), as a full path.
    # Only a folder on disk: not a registry or other PowerShell drive, not a drive's root, and not %VARIABLES%,
    # which PATH would expand into another folder than the one installed to (looked for in the full path: the
    # folder PowerShell is in too).
    if ([string]::IsNullOrWhiteSpace($Dir)) { throw "-Dir is empty; give the folder to install to, or leave -Dir out for $(Join-Path $env:LOCALAPPDATA 'Programs\doppeldesk')" }
    $provider = $null; $drive = $null
    $Dir = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($Dir, [ref]$provider, [ref]$drive)
    if ($provider.Name -ne 'FileSystem') { throw "-Dir must be a folder on disk, not a $($provider.Name) path; nothing was changed" }
    if ($Dir.TrimEnd('\') -eq [IO.Path]::GetPathRoot($Dir).TrimEnd('\')) { throw "-Dir '$Dir' is the root of a drive; give a folder in it" }
    if ($Dir.Contains('%')) { throw "-Dir '$Dir' has a '%' in it; give the folder as it is, without %VARIABLES%" }
    if ($Dir.Contains(';')) { throw "-Dir '$Dir' has a ';' in it, which PATH cannot hold; choose another folder" }
    $strangers = @(Get-Strangers $Dir)
    if ($strangers) {
        throw "$Dir holds what is not doppeldesk's ($($strangers -join ', ')); nothing was changed. Move that out, or choose another folder with -Dir."
    }
    # The folder is doppeldesk's when its mark is in it (an empty file: one with something in it, or a link, was
    # refused above). Anything else that is there and not empty is the person's, even with files by the release's
    # names in it. install.ps1 was never released without the mark; a folder where the zip was unpacked by hand
    # gets an empty .doppeldesk by hand, or is emptied first (README).
    $markPath = Join-Path $Dir $mark
    $there = Test-Path -LiteralPath $Dir
    $owned = $there -and (Test-Path -LiteralPath $markPath -PathType Leaf)
    $empty = -not $there -or @(Get-DirEntries $Dir).Count -eq 0

    if ($Uninstall) {
        if (-not $there) {
            # Gone already: an uninstall whose PATH change did not work is finished by running it again.
            if ((-not $NoPath) -and (Set-UserPath $Dir $false)) { Write-Host "$Dir was gone already; removed it from your PATH."; return }
            throw "$Dir holds no doppeldesk install; nothing was removed"
        }
        if (-not $owned) {
            throw "$Dir has no doppeldesk mark (an empty $mark), so it is not taken for an install; nothing was removed"
        }
        # The files one by one, each by its name and nothing recursive: the programs first (a doppel still running
        # stops this there, with all else in place), then the other files and the skill's folders. Then PATH, then
        # the mark: until then the folder stays doppeldesk's, so an uninstall that stops at any step is finished by
        # running it again. Last the folder, empty.
        try {
            foreach ($rel in $copies + $programs + $docs) {
                $p = Join-Path $Dir $rel
                if (Test-Path -LiteralPath $p) { Remove-InstallFile $p }
            }
            foreach ($rel in $folders[($folders.Count - 1)..0]) {
                $p = Join-Path $Dir $rel
                if (Test-Path -LiteralPath $p) { Remove-InstallDir $p }
            }
        } catch { & $stop 'removing the files' $_ "Is doppel still running? Close the agents that use it and any 'doppel watch' window, then run -Uninstall again." }
        try { $fromPath = (-not $NoPath) -and (Set-UserPath $Dir $false) } catch { & $stop 'changing PATH' $_ 'Run -Uninstall again.' }
        try { Remove-InstallFile $markPath } catch { & $stop "removing $markPath" $_ 'Run -Uninstall again.' }
        try { Remove-InstallDir $Dir } catch { Write-Warning "the empty folder $Dir could not be removed ($_); delete it when nothing uses it" }
        Write-Host "doppeldesk removed from $Dir$(if ($fromPath) { ' and from your PATH' })."
        Write-Host "If you registered it with an agent, remove it there too: claude mcp remove doppeldesk / codex mcp remove doppeldesk"
        Write-Host "The agent skill, if installed: delete the doppeldesk folder in your agent's skills folder."
        return
    }

    if (-not $empty -and -not $owned) {
        throw "$Dir is not empty and has no doppeldesk mark (an empty $mark); nothing was changed. Choose another folder with -Dir, or see the README for a folder where the zip was unpacked by hand."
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
            $api = "https://api.github.com/repos/$repo/releases/" + $(if ($Version) { 'tags/v' + $Version.TrimStart('v', 'V') } else { 'latest' })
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

        $want = ("$(Get-Content -LiteralPath "$zipPath.sha256" -TotalCount 1)".Trim() -split '\s+')[0].ToLowerInvariant()
        $have = (Get-FileHash -LiteralPath $zipPath -Algorithm SHA256).Hash.ToLowerInvariant()
        if ($want -notmatch '^[0-9a-f]{64}$' -or $want -ne $have) {
            throw "checksum mismatch for $(Split-Path $zipPath -Leaf): the .sha256 file says '$want', the zip is $have. Nothing was installed."
        }
        Write-Host "sha256 ok: $have"

        # The zip holds exactly the files and folders this script knows, under one folder: read from its entries as
        # they are written (unpacking would tidy a name such as top/./README.md), each part of a name a plain name.
        # A release with other files needs the install.ps1 that came with it.
        Add-Type -AssemblyName System.IO.Compression.FileSystem
        $archive = [IO.Compression.ZipFile]::OpenRead($zipPath)
        try { $entries = @($archive.Entries | ForEach-Object { $_.FullName }) } finally { $archive.Dispose() }
        $tops = New-Object 'Collections.Generic.HashSet[string]'
        $seen = New-Object 'Collections.Generic.HashSet[string]'
        $found = New-Object Collections.ArrayList
        $extra = New-Object Collections.ArrayList
        foreach ($entry in $entries) {
            $parts = @($entry.Replace('\', '/').Split('/'))
            $isDir = $parts[-1] -eq ''
            if ($isDir) { $parts = @($parts[0..($parts.Count - 2)]) }
            if (@($parts | Where-Object { $_ -eq '' -or $_ -eq '.' -or $_ -eq '..' }).Count) { [void]$extra.Add($entry); continue }
            # A name twice: unpacking would keep one of them.
            if (-not $seen.Add($parts -join '/')) { [void]$extra.Add("$($parts -join '/') (twice)"); continue }
            [void]$tops.Add($parts[0])
            $rel = @($parts | Select-Object -Skip 1) -join '\'
            if (-not $rel) { if (-not $isDir) { [void]$extra.Add($entry) }; continue }
            if (& $holds $(if ($isDir) { $folders } else { $files }) $rel) { if (-not $isDir) { [void]$found.Add($rel) } } else { [void]$extra.Add($rel) }
        }
        if ($tops.Count -ne 1) { throw "the zip does not hold one folder at its top ($(@($tops) -join ', ')); nothing was installed" }
        $missing = @($files | Where-Object { -not (& $holds $found $_) })
        if ($missing -or $extra.Count) {
            throw "the zip does not hold what this installer knows (missing: $($missing -join ', '); not known: $($extra -join ', ')); nothing was installed. Use the install.ps1 of that release."
        }
        $out = Join-Path $work 'x'
        Expand-Archive -LiteralPath $zipPath -DestinationPath $out
        $from = Join-Path $out ([string]@($tops)[0])

        # The folder and its mark first: from here on the folder is doppeldesk's for a later run, wherever this one
        # stops. Until a program is moved, a step that fails takes away what this run made.
        $madeDir = -not $there
        if ($madeDir) {
            # The first folder of the path that is not there is made too (with those under it): it is said which.
            $first = $Dir; while (-not (Test-Path -LiteralPath (Split-Path $first))) { $first = Split-Path $first }
            New-Item -ItemType Directory -Path $Dir | Out-Null; [void]$did.Add("made the folder $first$(if ($first -ne $Dir) { " and those in it to $Dir" })")
        }
        $madeMark = -not (Test-Path -LiteralPath $markPath)
        $wrote = New-Object Collections.ArrayList
        # What this run made goes again; the mark and the folder only once every copy it wrote is gone (a folder with
        # doppeldesk's copies and no mark would be taken by no later run).
        $undo = {
            foreach ($p in $wrote) {
                if (Test-Path -LiteralPath $p) { try { Remove-InstallFile $p } catch { } }
            }
            if (@($wrote | Where-Object { Test-Path -LiteralPath $_ }).Count) { return }
            if ($madeMark) { try { Remove-InstallFile $markPath } catch { } }
            if ($madeDir) { try { Remove-InstallDir $Dir } catch { } }
        }
        try {
            if ($madeMark) { New-Item -ItemType File -Path $markPath | Out-Null; [void]$did.Add("wrote $markPath") }
            # Copies an install left (moved aside by the last one, or written by one that stopped): gone before
            # anything is written. One that a doppel still runs from stays, and nothing is done.
            foreach ($rel in $copies) {
                $p = Join-Path $Dir $rel
                try { if (Test-Path -LiteralPath $p) { Remove-InstallFile $p } }
                catch { throw "$p could not be removed ($($_.Exception.Message)); a doppel started before the last install may still run from it: close it and run this again" }
            }
            # Both new programs beside the old ones: when one cannot be written, the install there is untouched.
            # What is at those names now is this run's (the copies there were removed above), part-written too.
            foreach ($rel in $programs) {
                $p = Join-Path $Dir (Get-AsideName $rel 'new')
                [void]$wrote.Add($p)
                Copy-InstallFile (Join-Path $from $rel) $p
            }
        } catch {
            $err = $_
            & $undo
            & $stop 'writing the new programs' $err ''
        }
        # Then only renames, four: the old doppel.exe aside, the old doppel-guest.exe aside, the new doppel-guest.exe
        # in, the new doppel.exe in. Whenever doppel.exe is there, the doppel-guest.exe beside it is of its release
        # (a doppel that runs can be renamed, not written over). When a rename fails, the ones done are undone in
        # the opposite order, and an undo that fails stops the rest: doppel.exe is then not there at all rather
        # than beside a doppel-guest.exe of another release, and running this again (or -Uninstall) finishes.
        $at = { param($name) Join-Path $Dir $name }
        $had = (Test-Path -LiteralPath (& $at $main)) -or (Test-Path -LiteralPath (& $at $helper))
        $movedMain = $movedHelper = $placedHelper = $false
        try {
            if (Test-Path -LiteralPath (& $at $main)) { Move-InstallFile (& $at $main) (Get-AsideName $main); $movedMain = $true }
            if (Test-Path -LiteralPath (& $at $helper)) { Move-InstallFile (& $at $helper) (Get-AsideName $helper); $movedHelper = $true }
            Move-InstallFile (& $at (Get-AsideName $helper 'new')) $helper; $placedHelper = $true
            Move-InstallFile (& $at (Get-AsideName $main 'new')) $main
        } catch {
            $err = $_
            try {
                if ($placedHelper) { Move-InstallFile (& $at $helper) (Get-AsideName $helper 'new') }
                if ($movedHelper) { Move-InstallFile (& $at (Get-AsideName $helper)) $helper }
                if ($movedMain) { Move-InstallFile (& $at (Get-AsideName $main)) $main }
            } catch {
                & $stop 'putting the programs in place' "$err; then putting the old ones back: $_" "doppel.exe is $(if (-not (Test-Path -LiteralPath (& $at $main))) { 'not ' })in the folder now. Run this again to install, or with -Uninstall to remove it."
            }
            & $undo
            & $stop 'putting the programs in place' $err ''
        }
        # The other files, written over in place: when one cannot be, the programs are the new pair already and
        # running this again writes the rest.
        try {
            foreach ($f in $folders) {
                $fp = Join-Path $Dir $f
                if (-not (Test-Path -LiteralPath $fp)) { New-Item -ItemType Directory -Path $fp | Out-Null; [void]$did.Add("made the folder $fp") }
            }
            foreach ($rel in $docs) {
                $to = Join-Path $Dir $rel
                Copy-InstallFile (Join-Path $from $rel) $to
            }
        } catch { & $stop 'writing the other files' $_ 'Run this again to finish.' }
        # The copies the last install moved aside, now that nothing of theirs runs any more (one that still runs
        # stays until the next install).
        foreach ($rel in $programs) { Remove-Item -LiteralPath (Join-Path $Dir (Get-AsideName $rel)) -Force -ErrorAction SilentlyContinue }
        try { $onPath = if ($NoPath) { $false } else { Set-UserPath $Dir $true } }
        catch { & $stop 'changing PATH' $_ 'Run this again, or add the folder to PATH yourself.' }

        $exe = Join-Path $Dir 'doppel.exe'
        Write-Host "Installed to $Dir$(if ('untold' -eq $onPath) { ' and added to your PATH (see the warning above)' } elseif ($onPath) { ' and added to your PATH (terminals opened from now on find it)' })."
        $failed = New-Object Collections.ArrayList
        # A command run here under 'Continue': a line a program writes to stderr is not an error of this script (with
        # this script's own output redirected, 2>&1, PowerShell 5.1 would stop at that line). A program (.exe, .cmd)
        # failed when its exit code says so (set to 0 first): its stderr lines, which PowerShell 5.1 also puts in
        # $Error when the output is redirected, are not that. A PowerShell command (a script, a function) failed when
        # it threw or wrote an error: a newest entry in $Error ($? stays true after a script that only wrote one; the
        # entry, not the count, as $Error may be full).
        $register = { param($name, $cmd)
            $ErrorActionPreference = 'Continue'
            $command = Get-Command $name -ErrorAction SilentlyContinue
            if (-not $command) {
                Write-Warning "$name was not found on PATH; register later with: $name $($cmd -join ' ')"
                return
            }
            $global:LASTEXITCODE = 0
            $last = if ($Error.Count) { $Error[0] } else { $null }
            $threw = $false
            try { & $name @cmd } catch { Write-Warning "$name $($cmd -join ' '): $_"; $threw = $true }
            $erred = $threw -or (@($command)[0].CommandType -ne 'Application' -and $Error.Count -and -not [object]::ReferenceEquals($Error[0], $last))
            if ($erred -or $LASTEXITCODE -ne 0) { [void]$failed.Add("$name $($cmd -join ' ') (exit code $LASTEXITCODE$(if ($erred) { ', an error' }))") }
        }
        if ($Claude) { & $register 'claude' @('mcp', 'add', '-s', 'user', 'doppeldesk', '--', $exe, 'mcp') }
        if ($Codex) { & $register 'codex' @('mcp', 'add', 'doppeldesk', '--', $exe, 'mcp') }
        if ($Skill) { & $register $exe @('skill', 'install') }
        if (-not ($Claude -or $Codex)) {
            Write-Host "Register it with your agent, for example: claude mcp add -s user doppeldesk -- `"$exe`" mcp"
        }
        if ($had) { Write-Host "Agents that are already running use the new version once they are restarted." }
        if ($failed) { throw "installed, but this did not work: $($failed -join '; ')" }
    } finally {
        [Net.ServicePointManager]::SecurityProtocol = $tls
        Remove-Item -LiteralPath $work -Recurse -Force -ErrorAction SilentlyContinue
    }
}
