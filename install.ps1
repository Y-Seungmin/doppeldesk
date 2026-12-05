# Installs doppeldesk for the current user: no administrator rights, nothing outside the user's own folders.
#
#   irm https://raw.githubusercontent.com/Y-Seungmin/doppeldesk/main/install.ps1 | iex
#   & ([scriptblock]::Create((irm https://raw.githubusercontent.com/Y-Seungmin/doppeldesk/main/install.ps1))) -Claude -Skill
#   .\install.ps1 -Exe .\doppel.exe      (a release's doppel.exe already downloaded; its .sha256 beside it)
#   .\install.ps1 -Uninstall
#
# It downloads the release's doppel.exe and its .sha256 from GitHub, stops unless the two agree, copies it to
# %LOCALAPPDATA%\Programs\doppeldesk and adds that folder to the user's PATH. It registers doppeldesk with an
# agent only when asked (-Claude, -Codex), and installs the agent skill only when asked (-Skill).
#
# What it guards against: mistakes (a wrong -Dir, files of yours in it, an exe that is not the release's). Out of
# its scope: another program running as you that arranges or swaps the folder while this runs (links put in
# place, files changed between the look and the copy); a program with your rights could change the files anyway.
[CmdletBinding()]
# Named so that `irm | iex`, which runs this in the person's own session, leaves their variables alone; the
# switches are the short names.
param(
    # A release, as "0.2.1" or "v0.2.1". Default: the latest.
    [Alias('Version')][string]$DoppelVersion,
    # A release's doppel.exe on this computer instead of a download. Its .sha256 file must be beside it.
    [Alias('Exe')][string]$DoppelExe,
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
    $Version, $Exe, $Dir, $Claude, $Codex, $Skill, $NoPath, $Uninstall = $DoppelVersion, $DoppelExe, $DoppelDir, $DoppelClaude, $DoppelCodex, $DoppelSkill, $DoppelNoPath, $DoppelUninstall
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

    # The folder holds doppeldesk's files and nothing else: the release's program, doppel.exe, the files releases up
    # to 0.2.1 put beside it (the guest was a program of its own then: doppel-guest.exe, and the documents and the
    # skill's two folders), the copies an install makes of a program while it replaces it (<name>.new<.ext> written
    # before going in, <name>.old<.ext> moved aside, numbered while an earlier one is there: below), and the mark
    # (.doppeldesk, an empty file the release does not have) that says the folder is doppeldesk's. What else is
    # there, a folder in place of a file, or a link (junction, symbolic link) anywhere, and the folder is not touched
    # at all: no file of anyone else's can be written over or removed, and nothing outside it can be reached through
    # it. A name counts as the release spells it, case and all: a folder may tell case apart (SKILLS beside skills).
    $main, $oldHelper = 'doppel.exe', 'doppel-guest.exe'
    $programs = @($main)
    # What an earlier release put there: taken away by an install (the old guest moved aside, as it may still run a
    # session of a doppel started before) and by the uninstall.
    $oldDocs = @('README.md', 'LICENSE', 'THIRD-PARTY-NOTICES.txt', 'skills\doppeldesk\SKILL.md')
    $folders = @('skills', 'skills\doppeldesk')
    $files = @($main, $oldHelper) + $oldDocs
    function Get-AsideName([string]$rel, [string]$as = 'old') { [IO.Path]::ChangeExtension($rel, ".$as" + [IO.Path]::GetExtension($rel)) }
    # Written before going in: one that is there was left by an install that stopped.
    $copies = @(@($main, $oldHelper) | ForEach-Object { Get-AsideName $_ 'new' })
    # Moved aside, as a doppel may still run from it (a program that runs can be renamed, not removed):
    # <name>.old<.ext>, or while that one is there <name>.old1<.ext>, .old2 and on, the first free name. Each goes at
    # the end of an install once nothing runs from it; one that still runs stays for a later install, however many.
    function Test-AsideCopy([string]$rel) {
        @(@($main, $oldHelper) | Where-Object { $rel -cmatch ('^' + [regex]::Escape([IO.Path]::GetFileNameWithoutExtension($_)) + '\.old([1-9][0-9]*)?' + [regex]::Escape([IO.Path]::GetExtension($_)) + '\z') }).Count -gt 0
    }
    function Get-AsideCopies([string]$dir) { @(Get-DirEntries $dir | Where-Object { -not $_.PSIsContainer -and (Test-AsideCopy $_.Name) } | ForEach-Object { $_.Name }) }
    function Get-FreeAsideName([string]$dir, [string]$rel) {
        $name = Get-AsideName $rel
        for ($n = 1; Test-Path -LiteralPath (Join-Path $dir $name); $n++) { $name = Get-AsideName $rel "old$n" }
        $name
    }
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

    # Whether `path` names a file in `dir`: the two folders compared in their long form (8.3 short names, as in some
    # TEMP folders, are the same folder), each put in it while it is there (the folder, not the file: a program
    # removed already has no long form). A path that cannot be read is not.
    function Test-InFolder([string]$path, [string]$dir) {
        try {
            $parent = [IO.Path]::GetDirectoryName($path)
            try { $parent, $dir = [Doppeldesk.Win]::Long($parent), [Doppeldesk.Win]::Long($dir) } catch { }
            [string]::Equals($parent.TrimEnd('\'), $dir.TrimEnd('\'), [StringComparison]::OrdinalIgnoreCase)
        } catch { $false }
    }

    # What runs a program in the folder, as the path of its program says (not its name: a doppel run from anywhere
    # else is not touched). A process of another user, or one Windows does not tell about, is not seen; when the
    # processes cannot be listed, none is (a warning), and a program that runs stops the run where it did before.
    function Get-InstallProcesses([string]$dir) {
        try {
            # Once per PowerShell session: a second Add-Type of this name with another definition would fail.
            if (-not ('Doppeldesk.Win' -as [type])) { Add-Type -Namespace Doppeldesk -Name Win -MemberDefinition '[DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern IntPtr FindWindowEx(IntPtr parent, IntPtr after, string cls, string title); [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr h, out uint pid); [DllImport("user32.dll")] public static extern bool PostMessage(IntPtr h, uint msg, IntPtr w, IntPtr l); [DllImport("kernel32.dll", CharSet = CharSet.Unicode)] static extern uint GetLongPathNameW(string s, System.Text.StringBuilder b, uint n); public static string Long(string p) { var b = new System.Text.StringBuilder(32768); uint n = GetLongPathNameW(p, b, 32768); return n > 0 && n < 32768 ? b.ToString() : p; }' }
            @(Get-CimInstance Win32_Process | Where-Object { $_.ExecutablePath -and (Test-InFolder $_.ExecutablePath $dir) })
        } catch { Write-Warning "the programs that run could not be listed ($($_.Exception.Message)): close doppeldesk's tray and viewers yourself if this stops"; @() }
    }
    # doppeldesk's own windows among them: the tray's (`doppel tray`) and the window viewers' (`doppel watch`), by
    # their class. A process of `procs` with no such window (an agent's MCP server, a doppel in a terminal) is not one.
    function Find-InstallWindows($procs) {
        if (-not $procs) { return }
        $ids = @($procs | ForEach-Object { [uint32]$_.ProcessId })
        foreach ($class in 'DoppeldeskTray', 'DoppeldeskWatch') {
            $h = [IntPtr]::Zero
            while (($h = [Doppeldesk.Win]::FindWindowEx([IntPtr]::Zero, $h, $class, [NullString]::Value)) -ne [IntPtr]::Zero) {
                $owner = [uint32]0
                [void][Doppeldesk.Win]::GetWindowThreadProcessId($h, [ref]$owner)
                if ($ids -contains $owner) { [pscustomobject]@{ Window = $h; Id = $owner; Tray = $class -eq 'DoppeldeskTray' } }
            }
        }
    }
    # Each asked to close as its own Quit or close button does (WM_CLOSE: a viewer hands a control back first), then
    # waited for, 5 s in all; none is ended by force. One that is still there stops the run, the folder as it was.
    function Close-InstallWindow($w) { [void][Doppeldesk.Win]::PostMessage($w.Window, 0x10, [IntPtr]::Zero, [IntPtr]::Zero); [void]$did.Add("asked doppeldesk's $(if ($w.Tray) { 'tray' } else { 'window viewer' }) (process $($w.Id)) to close") }
    function Close-InstallWindows($found) {
        foreach ($w in $found) { Close-InstallWindow $w }
        $until = [DateTime]::UtcNow.AddSeconds(5)
        $left = @($found | ForEach-Object { $_.Id } | Sort-Object -Unique | Where-Object {
            $p = Get-Process -Id $_ -ErrorAction SilentlyContinue
            $p -and -not $p.WaitForExit([int][Math]::Max(0, ($until - [DateTime]::UtcNow).TotalMilliseconds))
        })
        if ($left) { & $stop "closing doppeldesk's tray and viewers" "process $($left -join ', ') did not close within 5 s" 'Close it yourself (the tray: Quit in its menu; a viewer: its window), then run this again.' }
    }

    # The tray's start with Windows (the Run value `doppeldesk` it writes: "<its program>" tray), taken out by the
    # uninstall when it starts a program of the folder; one that starts a doppel elsewhere, or anything else, stays.
    # (The tray's own settings, HKCU\Software\doppeldesk, stay.) True when it was taken out.
    function Remove-RunValue([string]$dir, [string]$key = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Run') {
        $k = Get-Item -LiteralPath $key -ErrorAction SilentlyContinue
        if (-not $k -or $k.GetValueNames() -notcontains 'doppeldesk') { return $false }
        if ([string]$k.GetValue('doppeldesk', '', 'DoNotExpandEnvironmentNames') -notmatch '^"([^"]+)" tray$') { return $false }
        if (-not (Test-InFolder $Matches[1] $dir)) { return $false }
        Remove-ItemProperty -LiteralPath $key -Name 'doppeldesk'
        [void]$did.Add("removed the tray's start with Windows ($key\doppeldesk)")
        return $true
    }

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
                $ours = if ($item.PSIsContainer) { & $holds $folders $rel } else { (& $holds $mayBe $rel) -or (Test-AsideCopy $rel) }
                if ((& $isLink $item) -or -not $ours -or ($rel -ceq $mark -and $item.Length)) { return @($rel) }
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
    # names in it. install.ps1 was never released without the mark; a folder where doppel.exe (or an earlier
    # release's zip) was put by hand gets an empty .doppeldesk by hand, or is emptied first (README).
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
        # A doppel that runs from the folder cannot be removed. doppeldesk's tray and viewers are closed; anything
        # else that runs it (an agent's MCP server) is not, and stops the run first, with nothing closed or removed.
        $procs = @(Get-InstallProcesses $Dir)
        $windows = @(Find-InstallWindows $procs)
        $others = @($procs | Where-Object { @($windows | ForEach-Object { $_.Id }) -notcontains $_.ProcessId })
        if ($others) {
            $what = @($others | ForEach-Object { "doppel $(([string]$_.CommandLine -replace '^\s*("[^"]*"|\S+)\s*', '').Trim()) (process $($_.ProcessId))" }) -join ', '
            throw "doppel runs from ${Dir}: $what; nothing was removed. An agent's MCP server (doppel mcp) ends when the agent is closed: close the agents that use doppeldesk (and any other doppel listed), then run -Uninstall again."
        }
        Close-InstallWindows $windows
        # The files one by one, each by its name and nothing recursive: the programs first (a doppel still running
        # stops this there, with all else in place), then the other files and the skill's folders. Then PATH, then
        # the mark: until then the folder stays doppeldesk's, so an uninstall that stops at any step is finished by
        # running it again. Last the folder, empty.
        try {
            foreach ($rel in @(Get-AsideCopies $Dir) + $copies + $programs + @($oldHelper) + $oldDocs) {
                $p = Join-Path $Dir $rel
                if (Test-Path -LiteralPath $p) { Remove-InstallFile $p }
            }
            foreach ($rel in $folders[($folders.Count - 1)..0]) {
                $p = Join-Path $Dir $rel
                if (Test-Path -LiteralPath $p) { Remove-InstallDir $p }
            }
        } catch { & $stop 'removing the files' $_ "Is doppel still running? Close the agents that use it and any 'doppel watch' window, then run -Uninstall again." }
        try { $fromPath = (-not $NoPath) -and (Set-UserPath $Dir $false) } catch { & $stop 'changing PATH' $_ 'Run -Uninstall again.' }
        try { $fromRun = Remove-RunValue $Dir } catch { & $stop "removing the tray's start with Windows" $_ 'Run -Uninstall again.' }
        try { Remove-InstallFile $markPath } catch { & $stop "removing $markPath" $_ 'Run -Uninstall again.' }
        try { Remove-InstallDir $Dir } catch { Write-Warning "the empty folder $Dir could not be removed ($_); delete it when nothing uses it" }
        Write-Host "doppeldesk removed from $Dir$(if ($fromPath) { ' and from your PATH' })$(if ($fromRun) { '; the tray no longer starts with Windows' })."
        Write-Host "If you registered it with an agent, remove it there too: claude mcp remove -s user doppeldesk (and -s local in a project's folder where it was registered for that project) / codex mcp remove doppeldesk"
        Write-Host "The agent skill, if installed: delete the doppeldesk folder in your agent's skills folder."
        return
    }

    if (-not $empty -and -not $owned) {
        throw "$Dir is not empty and has no doppeldesk mark (an empty $mark); nothing was changed. Choose another folder with -Dir, or see the README for a folder where doppel.exe was put by hand."
    }

    $work = Join-Path ([IO.Path]::GetTempPath()) ('doppeldesk-install-' + [Guid]::NewGuid().ToString('N'))
    New-Item -ItemType Directory -Path $work | Out-Null
    $tls = [Net.ServicePointManager]::SecurityProtocol
    try {
        # What is installed is a copy of its own, named as it goes in: what is checked is what is copied, whatever
        # happens to the file given meanwhile.
        $exePath = Join-Path $work $main
        if ($Exe) {
            $given = (Resolve-Path -LiteralPath $Exe).Path
            if (-not (Test-Path -LiteralPath "$given.sha256")) { throw "$given.sha256 is missing: the exe is not installed without its checksum" }
            Copy-Item -LiteralPath $given -Destination $exePath
            Copy-Item -LiteralPath "$given.sha256" -Destination "$exePath.sha256"
        } else {
            [Net.ServicePointManager]::SecurityProtocol = $tls -bor [Net.SecurityProtocolType]::Tls12
            $api = "https://api.github.com/repos/$repo/releases/" + $(if ($Version) { 'tags/v' + $Version.TrimStart('v', 'V') } else { 'latest' })
            $release = Invoke-RestMethod -Uri $api -UseBasicParsing -Headers @{ 'User-Agent' = 'doppeldesk-install' }
            $asset = @($release.assets | Where-Object { $_.name -eq $main })[0]
            $sum = if ($asset) { @($release.assets | Where-Object { $_.name -eq "$main.sha256" })[0] }
            if (-not $asset -or -not $sum) { throw "release $($release.tag_name) has no doppel.exe with its .sha256 (releases up to 0.2.1 are zips: download one from its release page and unpack it)" }
            Write-Host "Downloading $main ($($release.tag_name))"
            Invoke-WebRequest -Uri $asset.browser_download_url -OutFile $exePath -UseBasicParsing
            Invoke-WebRequest -Uri $sum.browser_download_url -OutFile "$exePath.sha256" -UseBasicParsing
        }

        $want = ("$(Get-Content -LiteralPath "$exePath.sha256" -TotalCount 1)".Trim() -split '\s+')[0].ToLowerInvariant()
        $have = (Get-FileHash -LiteralPath $exePath -Algorithm SHA256).Hash.ToLowerInvariant()
        if ($want -notmatch '^[0-9a-f]{64}$' -or $want -ne $have) {
            throw "checksum mismatch for $(if ($Exe) { Split-Path $Exe -Leaf } else { $main }): the .sha256 file says '$want', the exe is $have. Nothing was installed."
        }
        Write-Host "sha256 ok: $have"
        # doppeldesk's tray and viewers that run from the folder are closed before it is touched: they would run on
        # from the old program, moved aside, and the next install could not remove it. An agent's MCP server runs on
        # (it takes the new program once its agent restarts). A tray closed here is started again at the end.
        $closedTray = $false
        if ($owned) {
            $windows = @(Find-InstallWindows @(Get-InstallProcesses $Dir))
            Close-InstallWindows $windows
            $closedTray = @($windows | Where-Object { $_.Tray }).Count -gt 0
        }
        # A checksum says only that the file is the one its .sha256 was made for: given with -Exe, the file and its
        # .sha256 are taken as the person gives them (a file that is not doppel.exe would be installed as it is).
        $from = $work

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
            # Copies written by an install that stopped: gone before anything is written. One that cannot be removed
            # (held open) stops the run, and nothing is done.
            foreach ($rel in $copies) {
                $p = Join-Path $Dir $rel
                try { if (Test-Path -LiteralPath $p) { Remove-InstallFile $p } }
                catch { throw "$p could not be removed ($($_.Exception.Message)); close what holds it open and run this again" }
            }
            # The new program beside the old one: when it cannot be written, the install there is untouched. What is
            # at that name now is this run's (the copies there were removed above), part-written too.
            foreach ($rel in $programs) {
                $p = Join-Path $Dir (Get-AsideName $rel 'new')
                [void]$wrote.Add($p)
                Copy-InstallFile (Join-Path $from $rel) $p
            }
        } catch {
            $err = $_
            & $undo
            & $stop 'writing the new program' $err ''
        }
        # Then only renames, two: the old doppel.exe aside (a doppel that runs can be renamed, not written over), the
        # new one in. When the second fails the first is undone, and an undo that fails stops the rest: doppel.exe is
        # then not there at all, and running this again (or -Uninstall) finishes.
        $at = { param($name) Join-Path $Dir $name }
        $had = (Test-Path -LiteralPath (& $at $main)) -or (Test-Path -LiteralPath (& $at $oldHelper))
        $movedMain = $null
        try {
            if (Test-Path -LiteralPath (& $at $main)) { $aside = Get-FreeAsideName $Dir $main; Move-InstallFile (& $at $main) $aside; $movedMain = $aside }
            Move-InstallFile (& $at (Get-AsideName $main 'new')) $main
        } catch {
            $err = $_
            try {
                if ($movedMain) { Move-InstallFile (& $at $movedMain) $main }
            } catch {
                & $stop 'putting the program in place' "$err; then putting the old one back: $_" "doppel.exe is $(if (-not (Test-Path -LiteralPath (& $at $main))) { 'not ' })in the folder now. Run this again to install, or with -Uninstall to remove it."
            }
            & $undo
            & $stop 'putting the program in place' $err ''
        }
        # What an earlier release put beside it goes: its guest moved aside (it may still run), its other files
        # removed, then the skill's folders, empty by then. When one cannot be, the new program is in already and
        # running this again finishes.
        try {
            if (Test-Path -LiteralPath (& $at $oldHelper)) { Move-InstallFile (& $at $oldHelper) (Get-FreeAsideName $Dir $oldHelper) }
            foreach ($rel in $oldDocs) {
                $p = Join-Path $Dir $rel
                if (Test-Path -LiteralPath $p) { Remove-InstallFile $p }
            }
            foreach ($rel in $folders[($folders.Count - 1)..0]) {
                $p = Join-Path $Dir $rel
                if (Test-Path -LiteralPath $p) { Remove-InstallDir $p }
            }
        } catch { & $stop 'removing the files of an earlier release' $_ 'Run this again to finish.' }
        # The copies moved aside, by this install and earlier ones, that nothing runs from any more (one that still
        # runs stays until a later install). The new program is in already: when they cannot be listed, a warning.
        try { foreach ($rel in @(Get-AsideCopies $Dir)) { Remove-Item -LiteralPath (Join-Path $Dir $rel) -Force -ErrorAction SilentlyContinue } }
        catch { Write-Warning "the copies moved aside could not be listed ($($_.Exception.Message)); a later install takes them away" }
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
        if ($closedTray) {
            try { $tray = Start-Process -FilePath $exe -ArgumentList 'tray' -WindowStyle Hidden -PassThru; Write-Host "The tray, closed for this, was started again (process $($tray.Id))." }
            catch { Write-Warning "the tray was closed for this and could not be started again ($($_.Exception.Message)); start it with: doppel tray" }
        }
        if ($had) { Write-Host "Agents that are already running use the new version once they are restarted." }
        if ($failed) { throw "installed, but this did not work: $($failed -join '; ')" }
    } finally {
        [Net.ServicePointManager]::SecurityProtocol = $tls
        Remove-Item -LiteralPath $work -Recurse -Force -ErrorAction SilentlyContinue
    }
}
