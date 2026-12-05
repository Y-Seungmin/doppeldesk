# Checks of install.ps1 that touch nothing of the user's: how it edits a PATH (a string in, a string out), and how it
# reads and writes the value in the registry, on a key of its own that is deleted afterwards. Then, given a release's
# doppel.exe (its .sha256 beside it), an install from it into a temporary folder (PATH left alone), installs over
# doppels that still run (from each copy moved aside), refused exes, an install over one of an earlier release (a
# zip's files), and the uninstall; and the same run from a copy of install.ps1 whose operations on the folder fail
# where a check turns a fault on (DOPPEL_TEST_* variables), its PATH a registry key of the test's own.
#   powershell -NoProfile -ExecutionPolicy Bypass -File scripts/install_test.ps1 [-Exe dist\doppel.exe]
param([string]$Exe)
$ErrorActionPreference = 'Stop'
$script = Join-Path $PSScriptRoot '..\install.ps1'
# Only the functions, not the script: it would install.
$ast = [Management.Automation.Language.Parser]::ParseFile($script, [ref]$null, [ref]$null)
foreach ($f in $ast.FindAll({ $args[0] -is [Management.Automation.Language.FunctionDefinitionAst] }, $true)) {
    . ([scriptblock]::Create($f.Extent.Text))
}
$failed = 0
function Check([string]$name, $got, $want) {
    if ($got -ceq $want) { Write-Host "ok   $name" }
    else { Write-Host "FAIL $name`n     got  [$got]`n     want [$want]"; $script:failed++ }
}

$d = 'C:\Users\a\AppData\Local\Programs\doppeldesk'
# Added
Check 'add to an empty PATH' (Edit-PathList '' $d $true) $d
Check 'add to a PATH that is not there' (Edit-PathList $null $d $true) $d
Check 'add after the last entry' (Edit-PathList 'C:\x;C:\y' $d $true) "C:\x;C:\y;$d"
Check 'add after a closing semicolon' (Edit-PathList 'C:\x;' $d $true) "C:\x;;$d"
Check 'added and removed again: the same text, empty entries and all' (Edit-PathList (Edit-PathList 'C:\x;;' $d $true) $d $false) 'C:\x;;'
Check 'already there: nothing changes' (Edit-PathList "C:\x;$d;C:\y" $d $true) "C:\x;$d;C:\y"
Check 'there in other case and with a backslash: nothing changes' (Edit-PathList 'C:\x;c:\users\A\appdata\local\programs\DOPPELDESK\' $d $true) 'C:\x;c:\users\A\appdata\local\programs\DOPPELDESK\'
Check 'there in quotes: nothing changes' (Edit-PathList "`"$d`";C:\x" $d $true) "`"$d`";C:\x"
$env:DOPPEL_TEST_HOME = 'C:\Users\a'
Check 'an entry with a %VARIABLE% is another entry, never expanded' (Edit-PathList '%DOPPEL_TEST_HOME%\AppData\Local\Programs\doppeldesk;C:\x' $d $true) "%DOPPEL_TEST_HOME%\AppData\Local\Programs\doppeldesk;C:\x;$d"
Check 'other entries stay as written (%VARIABLE%, quotes, empty ones)' (Edit-PathList '%SystemRoot%\x;;"C:\a b"' $d $true) "%SystemRoot%\x;;`"C:\a b`";$d"
Check 'a folder that only begins the same is another folder' (Edit-PathList "${d}2" $d $true) "${d}2;$d"
# Removed
Check 'remove: only that entry goes' (Edit-PathList "C:\x;$d;C:\y" $d $false) 'C:\x;C:\y'
Check 'remove: every way it is written (not with a %VARIABLE%)' (Edit-PathList "$d\;C:\x;`"$d`";%DOPPEL_TEST_HOME%\AppData\Local\Programs\DoppelDesk" $d $false) 'C:\x;%DOPPEL_TEST_HOME%\AppData\Local\Programs\DoppelDesk'
# A variable changed in this PowerShell only does not make someone else's entry ours.
$env:DOPPEL_TEST_TOOLS = Split-Path $d
Check 'remove: an entry of the person''s with a %VARIABLE% stays, whatever this shell''s variables are' (Edit-PathList "%DOPPEL_TEST_TOOLS%\doppeldesk;$d;C:\x" $d $false) '%DOPPEL_TEST_TOOLS%\doppeldesk;C:\x'
Remove-Item Env:DOPPEL_TEST_TOOLS
Check 'remove: a folder that only begins the same stays' (Edit-PathList "${d}2;$d;C:\x" $d $false) "${d}2;C:\x"
Check 'remove: other entries stay as written' (Edit-PathList "%SystemRoot%\x;;$d;`"C:\a b`";" $d $false) "%SystemRoot%\x;;`"C:\a b`";"
Check 'remove: not there, nothing changes' (Edit-PathList 'C:\x;;' $d $false) 'C:\x;;'
Check 'remove: the only entry' (Edit-PathList $d $d $false) ''
$soft = $d.Replace('doppeldesk', "doppel$([char]0xAD)desk")
Check 'a name with a soft hyphen in it is another folder' (Edit-PathList "C:\x;$soft" $d $false) "C:\x;$soft"
Remove-Item Env:DOPPEL_TEST_HOME

# The registry: a value with %VARIABLES% stays REG_EXPAND_SZ and unexpanded; a REG_SZ stays REG_SZ.
# A key of its own, made for this run (a key that is there already is not touched).
$key = 'HKCU:\Software\doppeldesk-install-test-' + [Guid]::NewGuid().ToString('N')
if (Test-Path -LiteralPath $key) { throw "$key is there already" }
New-Item -Path $key | Out-Null
try {
    New-ItemProperty -LiteralPath $key -Name Path -Value '%SystemRoot%\system32;C:\x' -PropertyType ExpandString -Force | Out-Null
    $changed = Set-UserPath $d $true $key
    $again = Set-UserPath $d $true $key
    Check 'registry: added says so, and adding again changes nothing' "$changed $again" 'True False'
    $k = Get-Item -LiteralPath $key
    Check 'registry: added, still REG_EXPAND_SZ' ([string]$k.GetValueKind('Path')) 'ExpandString'
    Check 'registry: %VARIABLE% not expanded' ([string]$k.GetValue('Path', '', 'DoNotExpandEnvironmentNames')) "%SystemRoot%\system32;C:\x;$d"
    [void](Set-UserPath $d $false $key)
    Check 'registry: removed, the rest as it was' ([string](Get-Item -LiteralPath $key).GetValue('Path', '', 'DoNotExpandEnvironmentNames')) '%SystemRoot%\system32;C:\x'
    New-ItemProperty -LiteralPath $key -Name Path -Value 'C:\x' -PropertyType String -Force | Out-Null
    [void](Set-UserPath $d $true $key)
    Check 'registry: a REG_SZ stays REG_SZ' ([string](Get-Item -LiteralPath $key).GetValueKind('Path')) 'String'
    Remove-ItemProperty -LiteralPath $key -Name Path
    [void](Set-UserPath $d $true $key)
    Check 'registry: no PATH yet: one is made, REG_EXPAND_SZ' ("{0}|{1}" -f (Get-Item -LiteralPath $key).GetValueKind('Path'), (Get-Item -LiteralPath $key).GetValue('Path')) "ExpandString|$d"
} finally {
    Remove-Item -LiteralPath $key -Recurse -Force
}

if ($Exe) {
    $exePath = (Resolve-Path -LiteralPath $Exe).Path
    $work = Join-Path ([IO.Path]::GetTempPath()) ('doppeldesk-install-test-' + [Guid]::NewGuid().ToString('N'))
    New-Item -ItemType Directory -Path $work | Out-Null
    $to = Join-Path $work 'inst'
    # Its errors are read as text: a refused exe is what is checked. One line: a long message wraps mid-word.
    $run = { param($a) $ErrorActionPreference = 'Continue'; (& powershell -NoProfile -ExecutionPolicy Bypass -File $script @a 2>&1 | Out-String) -replace "`r?`n", '' }
    $runFile = { param($file, $a) $ErrorActionPreference = 'Continue'; (& powershell -NoProfile -ExecutionPolicy Bypass -File $file @a 2>&1 | Out-String) -replace "`r?`n", '' }
    $names = { param($dir) (@(Get-ChildItem -LiteralPath $dir -Force | ForEach-Object Name | Sort-Object) -join ',') }
    # install.ps1 with faults that a check turns on, and nothing else of it changed: a line first in the body of
    # each operation on the folder, which fails it when its variable says so (a rename by its number, and the
    # renames are written down in order), and Set-UserPath's key is one of the test's own.
    $pathKey = 'HKCU:\Software\doppeldesk-install-test-path-' + [Guid]::NewGuid().ToString('N')
    $faults = @{
        'Move-InstallFile' = '$script:moves++; Add-Content -LiteralPath $env:DOPPEL_TEST_LOG -Value "$script:moves $(Split-Path $path -Leaf) -> $name"; if (@("$env:DOPPEL_TEST_MOVES" -split ",") -contains "$script:moves") { throw "injected: rename $script:moves" }'
        'Copy-InstallFile' = 'if ($env:DOPPEL_TEST_COPY -and $to -like $env:DOPPEL_TEST_COPY) { throw "injected: copy to $to" }'
        'Remove-InstallDir' = 'if ($env:DOPPEL_TEST_DIR -and $path -eq $env:DOPPEL_TEST_DIR) { throw "injected: remove $path" }'
        'Remove-InstallFile' = 'if ($env:DOPPEL_TEST_REMOVE -and $path -like $env:DOPPEL_TEST_REMOVE) { throw "injected: remove $path" }'
        'Set-UserPath' = 'if ($env:DOPPEL_TEST_PATH) { throw "injected: PATH" }'
        'Get-DirEntries' = '$script:lists++; if ("$script:lists" -eq $env:DOPPEL_TEST_LIST) { throw "injected: list $path" }'
    }
    $src = [IO.File]::ReadAllText($script)
    $tree = [Management.Automation.Language.Parser]::ParseInput($src, [ref]$null, [ref]$null)
    $defs = @($tree.FindAll({ $args[0] -is [Management.Automation.Language.FunctionDefinitionAst] -and $faults.ContainsKey($args[0].Name) }, $true))
    if ($defs.Count -ne $faults.Count) { throw "install.ps1 does not define each of $($faults.Keys -join ', ') once" }
    # From the last to the first, so the places of the ones before stay right.
    foreach ($f in @($defs | Sort-Object { $_.Body.Extent.StartOffset } -Descending)) {
        $at = $f.Body.Extent.StartOffset + 1
        $src = $src.Substring(0, $at) + "`n" + $faults[$f.Name] + "`n" + $src.Substring($at)
    }
    $defaultKey = "[string]`$key = 'HKCU:\Environment'"
    if ([regex]::Matches($src, [regex]::Escape($defaultKey)).Count -ne 1) { throw 'Set-UserPath has no default key to change' }
    $src = $src.Replace($defaultKey, "[string]`$key = '$pathKey'")
    # The Run key too: one of the test's own.
    $runKey = 'HKCU:\Software\doppeldesk-install-test-run-' + [Guid]::NewGuid().ToString('N')
    $defaultRun = "[string]`$key = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Run'"
    if ([regex]::Matches($src, [regex]::Escape($defaultRun)).Count -ne 1) { throw 'Remove-RunValue has no default key to change' }
    $src = $src.Replace($defaultRun, "[string]`$key = '$runKey'")
    $faulty = Join-Path $work 'install-faulty.ps1'
    [IO.File]::WriteAllText($faulty, $src, (New-Object Text.UTF8Encoding $true))
    $env:DOPPEL_TEST_LOG = Join-Path $work 'moves.log'
    $setFaults = { param([hashtable]$on)
        foreach ($n in 'MOVES', 'COPY', 'DIR', 'PATH', 'REMOVE', 'LIST') { Remove-Item "Env:DOPPEL_TEST_$n" -ErrorAction SilentlyContinue }
        foreach ($k in $on.Keys) { Set-Item "Env:DOPPEL_TEST_$k" $on[$k] }
        Remove-Item -LiteralPath $env:DOPPEL_TEST_LOG -ErrorAction SilentlyContinue
    }
    New-Item -Path $pathKey | Out-Null
    New-ItemProperty -LiteralPath $pathKey -Name Path -Value 'C:\x' -PropertyType ExpandString | Out-Null
    $onKey = { param($dir) @(([string](Get-Item -LiteralPath $pathKey).GetValue('Path', '', 'DoNotExpandEnvironmentNames')) -split ';') -contains $dir }
    try {
        $out = & $run @('-Exe', $exePath, '-Dir', $to, '-NoPath')
        Check 'install from the exe: doppel.exe and the mark, nothing else' ((Test-Path (Join-Path $to 'doppel.exe')) -and $out -match 'sha256 ok' -and (@(Get-ChildItem -LiteralPath $to -Force | ForEach-Object Name | Sort-Object) -join ',') -eq '.doppeldesk,doppel.exe') $true
        $v = & (Join-Path $to 'doppel.exe') --version
        # A doppel that runs: an MCP server waiting on its input, as an agent keeps it.
        $mcpFrom = { param($dir)
            $si = New-Object Diagnostics.ProcessStartInfo (Join-Path $dir 'doppel.exe'), 'mcp'
            $si.UseShellExecute = $false; $si.RedirectStandardInput = $true; $si.RedirectStandardOutput = $true; $si.CreateNoWindow = $true
            [Diagnostics.Process]::Start($si)
        }
        # What an install said (installed, or what it could not remove) and what the folder holds then.
        $state = { param($out) "$(if ($out -match 'Installed to') { 'installed' } elseif ($out -match '[^\\]+ could not be removed') { $Matches[0] } else { 'stopped' }): $(& $names $to)" }
        $want = { param([string[]]$aside) "installed: $((@('.doppeldesk', 'doppel.exe') + @($aside) | Where-Object { $_ } | Sort-Object) -join ',')" }
        $running = New-Object Collections.ArrayList
        try {
            $p = & $mcpFrom $to
            [void]$running.Add($p)
            $out = & $run @('-Exe', $exePath, '-Dir', $to, '-NoPath')
            Check 'install again over a doppel that runs' ($out -match 'sha256 ok' -and (& (Join-Path $to 'doppel.exe') --version) -eq $v) $true
            $held = -not $p.HasExited -and (Test-Path (Join-Path $to 'doppel.old.exe'))
            Check 'the running one was moved aside' $held $true
            # Upgraded again and again, the agents not restarted in between: a doppel runs from each copy moved
            # aside. Each install finishes; a copy that runs stays (the next one moved aside takes the next free
            # name), and one that no longer runs is taken away by the next install.
            [void]$running.Add((& $mcpFrom $to))
            $out = & $run @('-Exe', $exePath, '-Dir', $to, '-NoPath')
            Check 'upgraded again while the doppel moved aside last time still runs, and the one moved aside now: both stay' (& $state $out) (& $want 'doppel.old.exe', 'doppel.old1.exe')
            [void]$running.Add((& $mcpFrom $to))
            $out = & $run @('-Exe', $exePath, '-Dir', $to, '-NoPath')
            Check 'and again, three generations running: the third under the next free name' (& $state $out) (& $want 'doppel.old.exe', 'doppel.old1.exe', 'doppel.old2.exe')
            $running[1].Kill(); $running[1].WaitForExit()
            $out = & $run @('-Exe', $exePath, '-Dir', $to, '-NoPath')
            Check 'the one between no longer runs: the next install takes it away, and the copy it moved aside itself' (& $state $out) (& $want 'doppel.old.exe', 'doppel.old2.exe')
            Check '(the installs stopped none of the doppels that run)' (@($running | Where-Object { $_.HasExited }).Count) 1
        } finally {
            foreach ($q in $running) { if (-not $q.HasExited) { $q.Kill() }; $q.WaitForExit() }
        }
        $out = & $run @('-Exe', $exePath, '-Dir', $to, '-NoPath')
        Check 'none runs any more: the next install takes every copy moved aside away' (& $state $out) (& $want)
        Copy-Item -LiteralPath $exePath (Join-Path $work 'bad.exe')
        Set-Content -LiteralPath (Join-Path $work 'bad.exe.sha256') ('0' * 64 + '  doppel.exe')
        $out = & $run @('-Exe', (Join-Path $work 'bad.exe'), '-Dir', (Join-Path $work 'no'), '-NoPath')
        Check 'an exe that does not match its .sha256 is not installed' ($out -match 'checksum mismatch' -and -not (Test-Path (Join-Path $work 'no'))) $true
        Copy-Item -LiteralPath $exePath (Join-Path $work 'nosum.exe')
        $out = & $run @('-Exe', (Join-Path $work 'nosum.exe'), '-Dir', (Join-Path $work 'no'), '-NoPath')
        Check 'an exe with no .sha256 is not installed' ($out -match 'is missing' -and -not (Test-Path (Join-Path $work 'no'))) $true

        # A folder that holds anything not doppeldesk's is not touched, by an install or the uninstall.
        $refused = { param($what, $dir, $a) $o = & $run $a; Check $what ($o -match 'holds what is not doppeldesk' -and (Test-Path -LiteralPath $dir)) $true }
        Set-Content -LiteralPath (Join-Path $to 'README.old.md') 'mine'
        $before = (Get-FileHash (Join-Path $to 'doppel.exe')).Hash
        & $refused 'an install into a folder with a file of the person''s in it changes nothing' $to @('-Exe', $exePath, '-Dir', $to, '-NoPath')
        & $refused 'nor does the uninstall' $to @('-Uninstall', '-Dir', $to, '-NoPath')
        Check '(the file and the install are as they were)' ((Get-Content (Join-Path $to 'README.old.md')) -eq 'mine' -and (Get-FileHash (Join-Path $to 'doppel.exe')).Hash -eq $before) $true
        Remove-Item -LiteralPath (Join-Path $to 'README.old.md')
        # Only the names an install gives a copy it moves aside are doppeldesk's: not one numbered otherwise, nor
        # with a digit other than 0-9, nor in another case.
        foreach ($f in 'doppel.old01.exe', "doppel.old$([char]0x661).exe", 'doppel.OLD1.exe') {
            Set-Content -LiteralPath (Join-Path $to $f) 'mine'
            & $refused "a file named $($f -replace [char]0x661, '<U+0661>') is not doppeldesk's" $to @('-Exe', $exePath, '-Dir', $to, '-NoPath')
            Remove-Item -LiteralPath (Join-Path $to $f)
        }
        $mine = Join-Path $work 'mine'
        New-Item -ItemType Directory -Path (Join-Path $mine 'doppeldesk') | Out-Null
        Set-Content -LiteralPath (Join-Path $mine 'doppeldesk\SKILL.md') 'mine'
        New-Item -ItemType Junction -Path (Join-Path $to 'skills') -Target $mine | Out-Null
        # What is under the junction is not even looked at: its target is one this user cannot list.
        $me = '*' + [Security.Principal.WindowsIdentity]::GetCurrent().User.Value
        & icacls $mine /deny "${me}:(RD)" | Out-Null
        $denied = $LASTEXITCODE -eq 0 -and $(try { [void][IO.Directory]::GetFileSystemEntries($mine); $false } catch { $_.Exception.InnerException -is [UnauthorizedAccessException] })
        Check '(the junction''s target cannot be listed by this user, as the next checks need)' $denied $true
        try {
            & $refused 'a folder with a junction in it is not touched' $to @('-Exe', $exePath, '-Dir', $to, '-NoPath')
            Check '(nothing written through the junction)' ((Get-Content (Join-Path $mine 'doppeldesk\SKILL.md')) -eq 'mine') $true
            & $refused 'nor removed through it' $to @('-Uninstall', '-Dir', $to, '-NoPath')
            Check '(nothing removed through the junction)' (Test-Path (Join-Path $mine 'doppeldesk\SKILL.md')) $true
        } finally { & icacls $mine /remove:d $me | Out-Null }
        [IO.Directory]::Delete((Join-Path $to 'skills'))
        $odd = Join-Path $work 'odd'
        New-Item -ItemType Directory -Path (Join-Path $odd 'doppel.exe') | Out-Null
        & $refused 'a folder named doppel.exe in the way is not installed into' $odd @('-Exe', $exePath, '-Dir', $odd, '-NoPath')
        Set-Content -LiteralPath (Join-Path $mine 'notes.txt') 'mine'
        & $refused 'uninstall of a folder that is not an install refuses' $mine @('-Uninstall', '-Dir', $mine, '-NoPath')

        # The program there made different from the release's, to tell them apart. When the new one cannot be
        # written (a copy left by an install that was stopped is held open), the old one is as it was.
        [IO.File]::AppendAllText((Join-Path $to 'doppel.exe'), 'old')
        $sums = { (Get-FileHash -LiteralPath (Join-Path $to 'doppel.exe')).Hash }
        $before = & $sums
        $lock = [IO.File]::Open((Join-Path $to 'doppel.new.exe'), 'OpenOrCreate', 'ReadWrite', 'None')
        try { $out = & $run @('-Exe', $exePath, '-Dir', $to, '-NoPath') } finally { $lock.Close() }
        Check 'a copy left by a stopped install, held open, stops the run; the old program is as it was' ($out -match 'could not be removed' -and (& $sums) -eq $before) $true
        # When the old one cannot be moved aside (held open), nothing is left beside it.
        $lock = [IO.File]::Open((Join-Path $to 'doppel.exe'), 'Open', 'Read', 'Read')
        try { $out = & $run @('-Exe', $exePath, '-Dir', $to, '-NoPath') } finally { $lock.Close() }
        Check 'an old program that cannot be moved aside: it is as it was, nothing beside it' ($out -match 'putting the program in place failed' -and (& $sums) -eq $before -and -not (Test-Path (Join-Path $to 'doppel.old.exe')) -and -not (Test-Path (Join-Path $to 'doppel.new.exe'))) $true

        # The uninstall removes the folder; a folder given relative to where the script runs is made full.
        Start-Sleep -Milliseconds 500
        $out = & $run @('-Exe', $exePath, '-Dir', $to, '-NoPath')
        # An uninstall that stops part way (a file held open: one an earlier release left) leaves the folder's mark,
        # so the next one finishes it.
        Set-Content -LiteralPath (Join-Path $to 'THIRD-PARTY-NOTICES.txt') 'an earlier release'
        $lock = [IO.File]::Open((Join-Path $to 'THIRD-PARTY-NOTICES.txt'), 'Open', 'Read', 'Read')
        try { $out = & $run @('-Uninstall', '-Dir', $to, '-NoPath') } finally { $lock.Close() }
        Check 'an uninstall that stops part way leaves the mark (the programs, removed first, are gone)' ($out -match 'removing the files failed' -and -not (Test-Path (Join-Path $to 'doppel.exe')) -and (Test-Path (Join-Path $to 'THIRD-PARTY-NOTICES.txt')) -and (Test-Path (Join-Path $to '.doppeldesk'))) $true
        # Copies moved aside that nothing runs from any more go with the rest.
        foreach ($f in 'doppel.old.exe', 'doppel.old7.exe', 'doppel-guest.old2.exe') { Set-Content -LiteralPath (Join-Path $to $f) 'moved aside' }
        $out = & $run @('-Uninstall', '-Dir', $to, '-NoPath')
        Check 'uninstall removes the install, the copies moved aside, and its folder, and says nothing of PATH it did not touch' ((-not (Test-Path $to)) -and $out -notmatch 'from your PATH') $true
        # Relative to where PowerShell is, not to the process's working folder (run in one session that moves).
        # The paths reach that session in variables, so a quote in one (O'Brien) is only a character.
        $quoted = Join-Path $work "O'Brien"
        New-Item -ItemType Directory -Path $quoted | Out-Null
        Copy-Item -LiteralPath $exePath -Destination $quoted
        Copy-Item -LiteralPath "$exePath.sha256" -Destination $quoted
        $env:DOPPEL_TEST_EXE = Join-Path $quoted (Split-Path $exePath -Leaf)
        $env:DOPPEL_TEST_SCRIPT = $script
        $inSession = { param($where, $dir)
            $env:DOPPEL_TEST_WHERE = $where; $env:DOPPEL_TEST_DIRARG = $dir
            $sb = 'Set-Location -LiteralPath $env:DOPPEL_TEST_WHERE; & ([scriptblock]::Create((Get-Content -Raw -LiteralPath $env:DOPPEL_TEST_SCRIPT))) -Exe $env:DOPPEL_TEST_EXE -Dir "$env:DOPPEL_TEST_DIRARG" -NoPath'
            & { $ErrorActionPreference = 'Continue'; (& powershell -NoProfile -ExecutionPolicy Bypass -Command $sb 2>&1 | Out-String) -replace "`r?`n", '' }
        }
        $out = & $inSession $work '.\rel'
        Check 'a relative -Dir is where PowerShell is (the exe in a folder with a quote in its name)' ($out -match [regex]::Escape("Installed to $(Join-Path $work 'rel')")) $true
        # A '%' is looked for in the full path, the folder PowerShell is in too.
        $pct = Join-Path $work '%DOPPEL_TEST_X%'
        New-Item -ItemType Directory -Path $pct | Out-Null
        $out = & $inSession $pct '.\doppeldesk'
        Check 'a relative -Dir in a folder with a % in its name is refused' ($out -match "has a '%' in it" -and -not (Test-Path -LiteralPath (Join-Path $pct 'doppeldesk'))) $true
        # An empty -Dir is not the folder PowerShell is in, and a drive's root is not a folder to install to.
        $out = & $inSession $quoted ''
        Check 'an empty -Dir is refused' ($out -match '-Dir is empty' -and -not (Test-Path -LiteralPath (Join-Path $quoted '.doppeldesk'))) $true
        $out = & $run @('-Exe', $exePath, '-Dir', [IO.Path]::GetPathRoot($work), '-NoPath')
        Check 'a drive''s root is refused' ($out -match 'root of a drive') $true
        $out = & $run @('-Exe', $exePath, '-Dir', (Join-Path $work 'a;b'), '-NoPath')
        Check 'a -Dir with a semicolon is refused' ($out -match "has a ';' in it" -and -not (Test-Path -LiteralPath (Join-Path $work 'a;b'))) $true
        # A folder of the person's that holds only a file by one of the release's names is not an install.
        $readme = Join-Path $work 'readme-only'
        New-Item -ItemType Directory -Path $readme | Out-Null
        Set-Content -LiteralPath (Join-Path $readme 'README.md') 'mine'
        $out = & $run @('-Exe', $exePath, '-Dir', $readme, '-NoPath')
        Check 'a folder with only a README.md of the person''s is not installed into' ($out -match 'has no doppeldesk mark' -and (Get-Content (Join-Path $readme 'README.md')) -eq 'mine') $true
        # What an uninstall that did not finish left (doppel.exe gone, the rest there) is taken by the next one.
        $half = Join-Path $work 'half'
        $out = & $run @('-Exe', $exePath, '-Dir', $half, '-NoPath')
        Remove-Item -LiteralPath (Join-Path $half 'doppel.exe')
        $out = & $run @('-Uninstall', '-Dir', $half, '-NoPath')
        Check 'an uninstall that did not finish can be run again' (Test-Path -LiteralPath $half) $false
        # The uninstall does not take a folder of the person's that holds only files by the release's other names.
        $out = & $run @('-Uninstall', '-Dir', $readme, '-NoPath')
        Check 'uninstall of a folder with only a README.md of the person''s refuses' ($out -match 'not taken for an install' -and (Test-Path -LiteralPath (Join-Path $readme 'README.md'))) $true
        # Nor an empty folder.
        $empty = Join-Path $work 'empty'
        New-Item -ItemType Directory -Path $empty | Out-Null
        $out = & $run @('-Uninstall', '-Dir', $empty, '-NoPath')
        Check 'uninstall of an empty folder refuses' ($out -match 'not taken for an install' -and (Test-Path -LiteralPath $empty)) $true
        # A name that differs from the release's only by a character such as U+00AD is not the release's.
        $softDir = Join-Path $work 'soft'
        New-Item -ItemType Directory -Path $softDir | Out-Null
        Set-Content -LiteralPath (Join-Path $softDir "READ$([char]0xAD)ME.md") 'mine'
        & $refused 'a file whose name has a soft hyphen in it is not doppeldesk''s' $softDir @('-Uninstall', '-Dir', $softDir, '-NoPath')
        # -Dir only as a folder on disk, as it is.
        $out = & $run @('-Exe', $exePath, '-Dir', 'HKCU:\Software\doppeldesk-install-test-no', '-NoPath')
        Check 'a registry -Dir is refused' ($out -match 'must be a folder on disk' -and -not (Test-Path 'HKCU:\Software\doppeldesk-install-test-no')) $true
        $out = & $run @('-Exe', $exePath, '-Dir', (Join-Path $work '%TEMP%x'), '-NoPath')
        Check 'a -Dir with %VARIABLES% is refused' ($out -match "has a '%' in it" -and -not (Test-Path -LiteralPath (Join-Path $work '%TEMP%x'))) $true
        # A .sha256 with spaces first is read.
        $spaced = Join-Path $work 'spaced.exe'
        Copy-Item -LiteralPath $exePath -Destination $spaced
        Set-Content -LiteralPath "$spaced.sha256" ('  ' + (Get-FileHash -LiteralPath $spaced).Hash.ToLowerInvariant() + '  doppel.exe')
        $out = & $run @('-Exe', $spaced, '-Dir', (Join-Path $work 'spaced'), '-NoPath')
        Check 'a .sha256 with spaces before the sum is read' ($out -match 'sha256 ok' -and (Test-Path (Join-Path $work 'spaced\doppel.exe'))) $true
        # A .doppeldesk with something in it is not doppeldesk's mark: a folder with it and a README.md is the person's.
        $notMark = Join-Path $work 'notmark'
        New-Item -ItemType Directory -Path $notMark | Out-Null
        Set-Content -LiteralPath (Join-Path $notMark '.doppeldesk') 'mine'
        Set-Content -LiteralPath (Join-Path $notMark 'README.md') 'mine'
        $out = & $run @('-Exe', $exePath, '-Dir', $notMark, '-NoPath')
        $noInstall = $out -match 'holds what is not doppeldesk'
        $out = & $run @('-Uninstall', '-Dir', $notMark, '-NoPath')
        Check 'a .doppeldesk with something in it is not the mark: no install into the folder, nor uninstall' ($noInstall -and $out -match 'holds what is not doppeldesk' -and (Get-Content (Join-Path $notMark 'README.md')) -eq 'mine' -and (Get-Content (Join-Path $notMark '.doppeldesk')) -eq 'mine') $true
        # A registration that fails by a PowerShell error, with no exit code, is told as failed (a codex of the
        # test's own, first on PATH for that run: it writes an error and sets no exit code).
        $fake = Join-Path $work 'fakebin'
        New-Item -ItemType Directory -Path $fake | Out-Null
        Set-Content -LiteralPath (Join-Path $fake 'codex.ps1') 'Write-Error "fake codex: not registered"'
        $pathBefore = $env:PATH
        $env:PATH = "$fake;$env:PATH"
        try { $out = & $run @('-Exe', $exePath, '-Dir', (Join-Path $work 'reg'), '-NoPath', '-Codex') } finally { $env:PATH = $pathBefore }
        Check 'a registration that writes an error and sets no exit code is told as failed' ($out -match 'this did not work: codex' -and (Test-Path (Join-Path $work 'reg\doppel.exe'))) $true
        $native = Join-Path $work 'nativebin'
        New-Item -ItemType Directory -Path $native | Out-Null
        Set-Content -LiteralPath (Join-Path $native 'codex.cmd') "@echo a line on stderr 1>&2`r`n@exit /b 0"
        $env:DOPPEL_TEST_NATIVE = $native
        $env:DOPPEL_TEST_REGDIR = Join-Path $work 'reg2'
        # Run as `irm | iex` would, its output taken with 2>&1 (piped: only then does PowerShell 5.1 make a program's
        # stderr lines errors).
        $sb = '$env:PATH = $env:DOPPEL_TEST_NATIVE + [IO.Path]::PathSeparator + $env:PATH; & ([scriptblock]::Create((Get-Content -Raw -LiteralPath $env:DOPPEL_TEST_SCRIPT))) -Exe $env:DOPPEL_TEST_EXE -Dir $env:DOPPEL_TEST_REGDIR -NoPath -Codex 2>&1 | Out-String'
        $out = (& { $ErrorActionPreference = 'Continue'; & powershell -NoProfile -ExecutionPolicy Bypass -Command $sb 2>&1 | Out-String }) -replace "`r?`n", ''
        Check 'a program that writes a line on stderr and ends with 0, the output redirected: not a failure' ($out -match 'Installed to' -and $out -notmatch 'did not work') $true
        # An install of an earlier release (a zip's files: its guest, documents and skill, the mark): an install
        # over it leaves doppel.exe and the mark, nothing else.
        $earlier = { param($dir)
            New-Item -ItemType Directory -Path (Join-Path $dir 'skills\doppeldesk') -Force | Out-Null
            foreach ($f in 'doppel.exe', 'doppel-guest.exe', 'README.md', 'LICENSE', 'THIRD-PARTY-NOTICES.txt', 'skills\doppeldesk\SKILL.md') { Set-Content -LiteralPath (Join-Path $dir $f) 'an earlier release' }
            New-Item -ItemType File -Path (Join-Path $dir '.doppeldesk') | Out-Null
        }
        $old = Join-Path $work 'old'
        & $earlier $old
        $out = & $run @('-Exe', $exePath, '-Dir', $old, '-NoPath')
        $left = @(Get-ChildItem -LiteralPath $old -Force | ForEach-Object Name | Sort-Object) -join ','
        Check 'over an earlier release: doppel.exe and the mark are left, its other files gone' ($out -match 'once they are restarted' -and $left -eq '.doppeldesk,doppel.exe' -and (Get-FileHash -LiteralPath (Join-Path $old 'doppel.exe')).Hash -eq (Get-FileHash -LiteralPath $exePath).Hash) $true
        # Its guest still running (a session of a doppel started before runs it; here the release's exe run under
        # that name, which makes it a guest on a mailbox of the test's): moved aside, kept by an install run again
        # while it runs, and taken away by the next install once it has ended.
        $old2 = Join-Path $work 'old2'
        & $earlier $old2
        Copy-Item -LiteralPath $exePath -Destination (Join-Path $old2 'doppel-guest.exe') -Force
        $box = Join-Path $work 'box'
        New-Item -ItemType Directory -Path $box | Out-Null
        $g = Start-Process -FilePath (Join-Path $old2 'doppel-guest.exe') -ArgumentList "`"$box`"" -PassThru -WindowStyle Hidden
        try {
            for ($i = 0; $i -lt 100 -and -not (Test-Path (Join-Path $box 'ready.json')); $i++) { Start-Sleep -Milliseconds 100 }
            $out = & $run @('-Exe', $exePath, '-Dir', $old2, '-NoPath')
            $aside = (Test-Path (Join-Path $box 'ready.json')) -and (Test-Path (Join-Path $old2 'doppel-guest.old.exe')) -and -not (Test-Path (Join-Path $old2 'doppel-guest.exe'))
            $out = & $run @('-Exe', $exePath, '-Dir', $old2, '-NoPath')
            $kept = $out -match 'Installed to' -and -not $g.HasExited -and (Test-Path (Join-Path $old2 'doppel-guest.old.exe'))
        } finally { if (-not $g.HasExited) { $g.Kill() }; $g.WaitForExit() }
        $null = & $run @('-Exe', $exePath, '-Dir', $old2, '-NoPath')
        Check 'an earlier release''s guest that runs is moved aside, kept by an install run again meanwhile, then gone with the next install' ($aside -and $kept -and (& $names $old2) -eq '.doppeldesk,doppel.exe') $true
        # The uninstall takes such a folder too, a skill folder marked read-only with it.
        $ro = Join-Path $work 'ro'
        & $earlier $ro
        (Get-Item -LiteralPath (Join-Path $ro 'skills\doppeldesk')).Attributes = 'Directory, ReadOnly'
        $out = & $run @('-Uninstall', '-Dir', $ro, '-NoPath')
        Check 'uninstall takes an earlier release, its skill folder marked read-only too' (-not (Test-Path -LiteralPath $ro)) $true
        # A folder that tells case apart may hold SKILLS: not an earlier release's skills, so not doppeldesk's.
        $cased = Join-Path $work 'cased'
        $null = & $run @('-Exe', $exePath, '-Dir', $cased, '-NoPath')
        New-Item -ItemType Directory -Path (Join-Path $cased 'SKILLS') | Out-Null
        Set-Content -LiteralPath (Join-Path $cased 'SKILLS\notes.txt') 'mine'
        & $refused 'a folder SKILLS (not skills) is not doppeldesk''s: no install into it' $cased @('-Exe', $exePath, '-Dir', $cased, '-NoPath')
        & $refused 'nor an uninstall of it' $cased @('-Uninstall', '-Dir', $cased, '-NoPath')
        Check '(its file is as it was)' ((Get-Content (Join-Path $cased 'SKILLS\notes.txt')) -eq 'mine') $true

        # Faults where a step can fail (docs/design/install-redesign-neon.md, steps I1..I10, RB1..RB4, U1..U7; one
        # program now, so two renames).
        $hashOf = { param($dir, $name) $f = Join-Path $dir $name; if (Test-Path -LiteralPath $f) { (Get-FileHash -LiteralPath $f).Hash } else { 'none' } }
        $prog = { param($dir) & $hashOf $dir 'doppel.exe' }
        $newProg = (Get-FileHash -LiteralPath $exePath).Hash
        $leftover = { param($dir) @(Get-ChildItem -LiteralPath $dir -Force -Name | Where-Object { $_ -cmatch '\.(old[0-9]*|new)\.exe\z' }) }
        $makeOld = { param($dir) [IO.File]::AppendAllText((Join-Path $dir 'doppel.exe'), 'old') }

        # I6 and RB1..RB4: over an install made different (so the two releases can be told apart), each of the two
        # renames fails once: the old program is back, nothing left beside.
        $up = Join-Path $work 'up'
        $null = & $run @('-Exe', $exePath, '-Dir', $up, '-NoPath')
        & $makeOld $up
        $oldProg = & $prog $up
        foreach ($n in 1..2) {
            & $setFaults @{ MOVES = "$n" }
            $out = & $runFile $faulty @('-Exe', $exePath, '-Dir', $up, '-NoPath')
            $moves = @(Get-Content -LiteralPath $env:DOPPEL_TEST_LOG)
            Check "rename $n of 2 fails: the old program is back ($($moves -join '; '))" ($out -match 'putting the program in place failed' -and (& $prog $up) -eq $oldProg -and -not (& $leftover $up)) $true
        }
        # RB1, RB2: the new one's rename fails, and putting the old one back too: doppel.exe is not there at all; the
        # install or the uninstall run again finishes.
        foreach ($then in 'install', 'uninstall') {
            & $setFaults @{ MOVES = '2,3' }
            $out = & $runFile $faulty @('-Exe', $exePath, '-Dir', $up, '-NoPath')
            $closed = $out -match 'then putting the old one back.*doppel.exe is not in the folder now' -and -not (Test-Path -LiteralPath (Join-Path $up 'doppel.exe'))
            & $setFaults @{}
            if ($then -eq 'install') {
                $null = & $run @('-Exe', $exePath, '-Dir', $up, '-NoPath')
                $after = (& $prog $up) -eq $newProg -and -not (& $leftover $up)
                & $makeOld $up
            } else {
                $null = & $run @('-Uninstall', '-Dir', $up, '-NoPath')
                $after = -not (Test-Path -LiteralPath $up)
            }
            Check "renames 2,3 fail: no doppel.exe is left, and the $then run again finishes" ($closed -and $after) $true
        }
        # I4/I5 over an install: the new program cannot be written: the old one is as it was, no copy left.
        $null = & $run @('-Exe', $exePath, '-Dir', $up, '-NoPath')
        & $makeOld $up
        $oldProg = & $prog $up
        & $setFaults @{ COPY = '*doppel.new.exe' }
        $out = & $runFile $faulty @('-Exe', $exePath, '-Dir', $up, '-NoPath')
        Check 'over an install, the new program cannot be written: the old one is as it was' ($out -match 'writing the new program failed' -and (& $prog $up) -eq $oldProg -and -not (& $leftover $up)) $true
        # I4: a copy left by an earlier run, and an old copy still in use (held open): the install finishes, the copy
        # left is gone, the old copy stays until an install finds it unused.
        Set-Content -LiteralPath (Join-Path $up 'doppel-guest.new.exe') 'left'
        Set-Content -LiteralPath (Join-Path $up 'doppel.old.exe') 'in use'
        & $setFaults @{}
        $lock = [IO.File]::Open((Join-Path $up 'doppel.old.exe'), 'Open', 'Read', 'Read')
        try { $out = & $run @('-Exe', $exePath, '-Dir', $up, '-NoPath') } finally { $lock.Close() }
        $inUse = $out -match 'Installed to' -and (& $prog $up) -eq $newProg -and (& $names $up) -eq '.doppeldesk,doppel.exe,doppel.old.exe' -and (Get-Content (Join-Path $up 'doppel.old.exe')) -eq 'in use'
        $null = & $run @('-Exe', $exePath, '-Dir', $up, '-NoPath')
        Check 'an old copy in use: the install finishes, the copy left is gone, the old one stays until the next install' ($inUse -and (& $names $up) -eq '.doppeldesk,doppel.exe') $true
        # RB on a new folder: the new doppel.exe cannot be put in: nothing was installed, and the folder is gone again.
        $first = Join-Path $work 'first'
        & $setFaults @{ MOVES = '1' }
        $out = & $runFile $faulty @('-Exe', $exePath, '-Dir', $first, '-NoPath')
        Check 'a new folder whose doppel.exe cannot be put in: nothing installed, the folder gone again' ($out -match 'putting the program in place failed' -and -not (Test-Path -LiteralPath $first)) $true
        # The undo cannot remove a copy it wrote: the mark stays (the folder is still doppeldesk's) and the next
        # run finishes.
        $stuck = Join-Path $work 'stuck'
        & $setFaults @{ MOVES = '1'; REMOVE = '*doppel.new.exe' }
        $out = & $runFile $faulty @('-Exe', $exePath, '-Dir', $stuck, '-NoPath')
        $kept = (Test-Path (Join-Path $stuck '.doppeldesk')) -and (Test-Path (Join-Path $stuck 'doppel.new.exe'))
        & $setFaults @{}
        $firstIn = & $run @('-Exe', $exePath, '-Dir', $stuck, '-NoPath')
        Check 'the undo cannot remove its copy: the mark stays and the next run installs' ($kept -and (& $prog $stuck) -eq $newProg -and -not (& $leftover $stuck)) $true
        # 8R #7: the closing sentence: after an install over one, agents are told to restart; not after a new one.
        $again = & $run @('-Exe', $exePath, '-Dir', $stuck, '-NoPath')
        Check 'over an install the agents are told to restart; a new install does not say so' ($again -match 'once they are restarted' -and $firstIn -notmatch 'once they are restarted') $true
        # I3..I5: a new program that cannot be written, to a new folder and to an empty one: gone again, or empty.
        $fresh = Join-Path $work 'fresh'
        & $setFaults @{ COPY = '*doppel.new.exe' }
        $out = & $runFile $faulty @('-Exe', $exePath, '-Dir', $fresh, '-NoPath')
        $gone = $out -match 'writing the new program failed' -and -not (Test-Path -LiteralPath $fresh)
        New-Item -ItemType Directory -Path $fresh | Out-Null
        $out = & $runFile $faulty @('-Exe', $exePath, '-Dir', $fresh, '-NoPath')
        Check 'a new program that cannot be written: a new folder is gone again, an empty one left empty' ($gone -and $out -match 'writing the new program failed' -and (& $names $fresh) -eq '') $true
        # I7: over an earlier release, a file of its cannot be removed: the new program and the mark are there, PATH
        # not yet; run again, all of it and PATH (the test's key).
        Remove-Item -LiteralPath $fresh
        & $earlier $fresh
        & $setFaults @{ REMOVE = '*SKILL.md' }
        $out = & $runFile $faulty @('-Exe', $exePath, '-Dir', $fresh)
        $half = $out -match 'removing the files of an earlier release failed' -and (& $prog $fresh) -eq $newProg -and (Test-Path (Join-Path $fresh '.doppeldesk')) -and -not (& $onKey $fresh)
        & $setFaults @{}
        $out = & $runFile $faulty @('-Exe', $exePath, '-Dir', $fresh)
        $toldOk = $out -match 'terminals opened from now on find it' -and $out -notmatch 'see the warning'
        Check 'PATH changed: the message says new terminals find it' $toldOk $true
        Check 'a file of an earlier release cannot be removed: the new program is in, PATH not; run again, all of it' ($half -and (& $names $fresh) -eq '.doppeldesk,doppel.exe' -and (& $onKey $fresh)) $true
        # The copies moved aside cannot be listed at the end (the folder's third listing over an install: after the
        # look at what is in it and whether it is empty): a warning, and the rest is done, PATH too.
        $listed = Join-Path $work 'listed'
        $null = & $run @('-Exe', $exePath, '-Dir', $listed, '-NoPath')
        & $setFaults @{ LIST = '3' }
        $out = & $runFile $faulty @('-Exe', $exePath, '-Dir', $listed)
        & $setFaults @{}
        Check 'the copies moved aside cannot be listed at the end: a warning, and PATH is changed all the same' ($out -match 'could not be listed' -and $out -match 'Installed to' -and (& $prog $listed) -eq $newProg -and (& $onKey $listed)) $true
        # The tray's start with Windows: kept while it starts a doppel elsewhere; taken out with the install it starts.
        $runs = Join-Path $work 'runs'
        $null = & $runFile $faulty @('-Exe', $exePath, '-Dir', $runs, '-NoPath')
        New-Item -Path $runKey | Out-Null
        New-ItemProperty -LiteralPath $runKey -Name doppeldesk -Value "`"$(Join-Path $work 'elsewhere-run\doppel.exe')`" tray" -PropertyType String | Out-Null
        New-ItemProperty -LiteralPath $runKey -Name other -Value "`"$(Join-Path $runs 'doppel.exe')`" tray" -PropertyType String | Out-Null
        $out = & $runFile $faulty @('-Uninstall', '-Dir', $runs, '-NoPath')
        $kept = $out -notmatch 'no longer starts with Windows' -and (Get-Item -LiteralPath $runKey).GetValue('doppeldesk') -like '*elsewhere-run*'
        $null = & $runFile $faulty @('-Exe', $exePath, '-Dir', $runs, '-NoPath')
        Set-ItemProperty -LiteralPath $runKey -Name doppeldesk -Value "`"$(Join-Path $runs 'doppel.exe')`" tray"
        $out = & $runFile $faulty @('-Uninstall', '-Dir', $runs, '-NoPath')
        $values = @((Get-Item -LiteralPath $runKey).GetValueNames())
        Check "uninstall: the tray's start with Windows goes when it starts this install's program, not when it starts another" ($kept -and $out -match 'no longer starts with Windows' -and $values -notcontains 'doppeldesk' -and $values -contains 'other' -and -not (Test-Path -LiteralPath $runs)) $true
        # U3: doppel.exe in use: the install and PATH are as they were.
        $lock = [IO.File]::Open((Join-Path $fresh 'doppel.exe'), 'Open', 'Read', 'Read')
        try { $out = & $runFile $faulty @('-Uninstall', '-Dir', $fresh) } finally { $lock.Close() }
        Check 'uninstall with doppel.exe in use: the install and PATH are as they were' ($out -match 'removing the files failed' -and (& $names $fresh) -eq '.doppeldesk,doppel.exe' -and (& $onKey $fresh)) $true
        # U4: another file in use (one an earlier release left): the program is gone, the mark and PATH stay.
        Set-Content -LiteralPath (Join-Path $fresh 'THIRD-PARTY-NOTICES.txt') 'an earlier release'
        $lock = [IO.File]::Open((Join-Path $fresh 'THIRD-PARTY-NOTICES.txt'), 'Open', 'Read', 'Read')
        try { $out = & $runFile $faulty @('-Uninstall', '-Dir', $fresh) } finally { $lock.Close() }
        Check 'uninstall with another file in use: the mark and PATH stay' ($out -match 'removing the files failed' -and -not (Test-Path (Join-Path $fresh 'doppel.exe')) -and (Test-Path (Join-Path $fresh '.doppeldesk')) -and (& $onKey $fresh)) $true
        # U5: PATH cannot be changed: only the mark is left, PATH as it was.
        & $setFaults @{ PATH = '1' }
        $out = & $runFile $faulty @('-Uninstall', '-Dir', $fresh)
        Check 'uninstall where PATH cannot be changed: only the mark is left, and PATH' ($out -match 'changing PATH failed' -and (& $names $fresh) -eq '.doppeldesk' -and (& $onKey $fresh)) $true
        # U7: the folder cannot be removed: a warning, PATH changed already; an uninstall of the empty folder refuses.
        & $setFaults @{ DIR = $fresh }
        $out = & $runFile $faulty @('-Uninstall', '-Dir', $fresh)
        $warned = $out -match 'could not be removed' -and (Test-Path -LiteralPath $fresh) -and (& $names $fresh) -eq '' -and -not (& $onKey $fresh)
        & $setFaults @{}
        $out = & $runFile $faulty @('-Uninstall', '-Dir', $fresh)
        Check 'the folder cannot be removed: a warning, PATH is changed, and the empty folder is not taken again' ($warned -and $out -match 'not taken for an install') $true
        # A folder where doppel.exe was put by hand (no mark): not taken by an install or the uninstall; with an
        # empty .doppeldesk put in by hand, both take it. One with a .doppeldesk with something in it is the person's.
        $byHand = Join-Path $work 'byhand'
        New-Item -ItemType Directory -Path $byHand | Out-Null
        Copy-Item -LiteralPath $exePath -Destination (Join-Path $byHand 'doppel.exe')
        $noInstall = (& $run @('-Exe', $exePath, '-Dir', $byHand, '-NoPath')) -match 'has no doppeldesk mark'
        $noUninstall = (& $run @('-Uninstall', '-Dir', $byHand, '-NoPath')) -match 'not taken for an install'
        Set-Content -LiteralPath (Join-Path $byHand '.doppeldesk') 'notes of mine'
        & $refused 'a folder unpacked by hand with a .doppeldesk of the person''s: no install' $byHand @('-Exe', $exePath, '-Dir', $byHand, '-NoPath')
        & $refused 'nor uninstall (its .doppeldesk stays)' $byHand @('-Uninstall', '-Dir', $byHand, '-NoPath')
        $memo = (Get-Content (Join-Path $byHand '.doppeldesk')) -eq 'notes of mine'
        Set-Content -LiteralPath (Join-Path $byHand '.doppeldesk') '' -NoNewline
        $taken = (& $run @('-Exe', $exePath, '-Dir', $byHand, '-NoPath')) -match 'sha256 ok' -and (& $prog $byHand) -eq $newProg
        $null = & $run @('-Uninstall', '-Dir', $byHand, '-NoPath')
        Check 'a folder doppel.exe was put in by hand: refused without the mark, taken with an empty one put in by hand' ($noInstall -and $noUninstall -and $memo -and $taken -and -not (Test-Path -LiteralPath $byHand)) $true
        # doppeldesk's tray and viewers that run from the folder: closed by an install (the tray started again) and by
        # the uninstall, found by the path of their program, never ended by force; an MCP server is not closed. They
        # are stand-ins, so nothing is shown and no tray or viewer of the person's is ever the one: a copy of this
        # PowerShell named as a program of the folder (doppel.old.exe, which a tray started before the last install
        # runs), with a window of the tray's or a viewer's class that is never shown and that closes on WM_CLOSE as
        # theirs do ('stuck': it does not). The tray an install starts again is the real one (where the person's tray
        # runs, it ends at once).
        $null = Get-InstallProcesses $work
        $windowOf = { param($id, $class)
            $h = [IntPtr]::Zero
            while (($h = [Doppeldesk.Win]::FindWindowEx([IntPtr]::Zero, $h, $class, [NullString]::Value)) -ne [IntPtr]::Zero) {
                $o = [uint32]0
                [void][Doppeldesk.Win]::GetWindowThreadProcessId($h, [ref]$o)
                if ($o -eq $id) { return $true }
            }
            $false
        }
        $standInFile = Join-Path $work 'stand-in.ps1'
        [IO.File]::WriteAllText($standInFile, @'
param($class, $how)
Add-Type -TypeDefinition @"
using System;
using System.Runtime.InteropServices;
public static class StandIn {
    delegate IntPtr Proc(IntPtr h, uint m, IntPtr w, IntPtr l);
    [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)]
    struct WNDCLASS { public uint style; public Proc proc; public int clsExtra, wndExtra; public IntPtr instance, icon, cursor, background; public string menu, name; }
    [StructLayout(LayoutKind.Sequential)]
    struct MSG { public IntPtr hwnd; public uint message; public IntPtr w, l; public uint time; public int x, y; }
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern ushort RegisterClassW(ref WNDCLASS c);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern IntPtr CreateWindowExW(uint ex, string cls, string title, uint style, int x, int y, int w, int h, IntPtr parent, IntPtr menu, IntPtr instance, IntPtr param);
    [DllImport("user32.dll")] static extern IntPtr DefWindowProcW(IntPtr h, uint m, IntPtr w, IntPtr l);
    [DllImport("user32.dll")] static extern bool DestroyWindow(IntPtr h);
    [DllImport("user32.dll")] static extern void PostQuitMessage(int code);
    [DllImport("user32.dll")] static extern int GetMessageW(out MSG m, IntPtr h, uint min, uint max);
    [DllImport("user32.dll")] static extern IntPtr DispatchMessageW(ref MSG m);
    [DllImport("kernel32.dll", CharSet = CharSet.Unicode)] static extern IntPtr GetModuleHandleW(string name);
    static Proc keep;
    static bool stuck;
    static IntPtr OnMessage(IntPtr h, uint m, IntPtr w, IntPtr l) {
        if (m == 0x10) { if (!stuck) DestroyWindow(h); return IntPtr.Zero; }
        if (m == 0x2) { PostQuitMessage(0); return IntPtr.Zero; }
        return DefWindowProcW(h, m, w, l);
    }
    public static void Run(string name, bool s) {
        stuck = s;
        keep = OnMessage;
        IntPtr instance = GetModuleHandleW(null);
        WNDCLASS c = new WNDCLASS { proc = keep, instance = instance, name = name };
        if (RegisterClassW(ref c) == 0) throw new Exception("RegisterClassW failed");
        if (CreateWindowExW(0, name, "stand-in", 0, 0, 0, 0, 0, IntPtr.Zero, IntPtr.Zero, instance, IntPtr.Zero) == IntPtr.Zero) throw new Exception("CreateWindowExW failed");
        MSG msg;
        while (GetMessageW(out msg, IntPtr.Zero, 0, 0) > 0) DispatchMessageW(ref msg);
    }
}
"@
[StandIn]::Run($class, $how -eq 'stuck')
'@)
        $started = New-Object Collections.ArrayList
        $standIn = { param($program, $class, $how)
            $p = Start-Process -FilePath $program -ArgumentList @('-NoProfile', '-ExecutionPolicy', 'Bypass', '-File', "`"$standInFile`"", $class, $how) -PassThru -WindowStyle Hidden
            [void]$started.Add($p)
            $until = (Get-Date).AddSeconds(60)
            while (-not (& $windowOf $p.Id $class)) {
                if ($p.HasExited -or (Get-Date) -gt $until) { throw "the stand-in $class did not make its window" }
                Start-Sleep -Milliseconds 100
            }
            $p
        }
        $win = Join-Path $work 'win'
        $null = & $run @('-Exe', $exePath, '-Dir', $win, '-NoPath')
        $ps = Join-Path $PSHOME 'powershell.exe'
        $aside = Join-Path $win 'doppel.old.exe'
        $elsewhere = Join-Path $work 'elsewhere'
        New-Item -ItemType Directory -Path $elsewhere | Out-Null
        Copy-Item -LiteralPath $ps (Join-Path $elsewhere 'doppel.exe')
        # W1: an install over a tray that runs from the folder (from the copy the last install moved aside), with a
        # viewer running from elsewhere: the tray is closed, its program removed, the tray started again (with a
        # LOCALAPPDATA of the test's own); the other viewer runs on.
        Copy-Item -LiteralPath $ps $aside
        $tray = & $standIn $aside 'DoppeldeskTray' 'closes'
        $other = & $standIn (Join-Path $elsewhere 'doppel.exe') 'DoppeldeskWatch' 'closes'
        $local = $env:LOCALAPPDATA
        $env:LOCALAPPDATA = (New-Item -ItemType Directory -Path (Join-Path $work 'local')).FullName
        try { $out = & $run @('-Exe', $exePath, '-Dir', $win, '-NoPath') } finally { $env:LOCALAPPDATA = $local }
        # The tray started again: the real one, from the new program (where the person's tray runs, it ends at once);
        # ended at the end of the test if it still runs then.
        $again = if ($out -match 'started again \(process (\d+)\)') { Get-Process -Id ([int]$Matches[1]) -ErrorAction SilentlyContinue }
        if ($again) { [void]$started.Add($again) }
        Check 'an install closes the tray that runs from the folder, removes its program, and starts the tray again' ($out -match 'sha256 ok' -and $out -match 'started again \(process \d+\)' -and $tray.HasExited -and (& $names $win) -eq '.doppeldesk,doppel.exe') $true
        Check 'a viewer that runs from another folder is not closed, whatever its program is named' (-not $other.HasExited) $true
        # The tray started again has its window, or is gone (the person's tray runs), before the uninstall.
        $until = (Get-Date).AddSeconds(30)
        while ((Get-Date) -lt $until -and @(Get-InstallProcesses $win | Where-Object { -not (& $windowOf $_.ProcessId 'DoppeldeskTray') }).Count) { Start-Sleep -Milliseconds 200 }
        # W2: a viewer that does not close: the uninstall stops after 5 s, the folder as it was; it is not ended.
        Copy-Item -LiteralPath $ps $aside
        $before = & $names $win
        $stuck = & $standIn $aside 'DoppeldeskWatch' 'stuck'
        $out = & $run @('-Uninstall', '-Dir', $win, '-NoPath')
        Check 'a viewer that does not close stops the uninstall, the folder as it was; it is not ended' ($out -match 'did not close within 5 s' -and (& $names $win) -eq $before -and -not $stuck.HasExited) $true
        $stuck.Kill(); $stuck.WaitForExit()
        # W3: an MCP server that runs from the folder (as an agent keeps it), and a viewer: nothing is closed or
        # removed, and the uninstall says to close the agents.
        $viewer = & $standIn $aside 'DoppeldeskWatch' 'closes'
        $si = New-Object Diagnostics.ProcessStartInfo (Join-Path $win 'doppel.exe'), 'mcp'
        $si.UseShellExecute = $false; $si.RedirectStandardInput = $true; $si.RedirectStandardOutput = $true; $si.CreateNoWindow = $true
        $mcp = [Diagnostics.Process]::Start($si)
        [void]$started.Add($mcp)
        $out = & $run @('-Uninstall', '-Dir', $win, '-NoPath')
        Check 'an MCP server runs from the folder: the uninstall says to close the agents; nothing closed or removed' ($out -match 'doppel mcp \(process' -and $out -match 'close the agents' -and (& $names $win) -eq $before -and -not $mcp.HasExited -and -not $viewer.HasExited) $true
        $mcp.Kill(); $mcp.WaitForExit()
        # W4: the uninstall closes the viewer that runs from the folder and removes it all; the other runs on.
        $out = & $run @('-Uninstall', '-Dir', $win, '-NoPath')
        Check 'the uninstall closes a viewer that runs from the folder and removes the install; the other runs on' ($out -match 'doppeldesk removed' -and $viewer.HasExited -and -not (Test-Path -LiteralPath $win) -and -not $other.HasExited) $true
    } finally {
        foreach ($p in @($started)) { if ($p -and -not $p.HasExited) { $p.Kill(); $p.WaitForExit() } }
        & $setFaults @{}
        Remove-Item -LiteralPath $pathKey -Recurse -Force -ErrorAction SilentlyContinue
        Remove-Item -LiteralPath $runKey -Recurse -Force -ErrorAction SilentlyContinue
        Remove-Item -LiteralPath $work -Recurse -Force -ErrorAction SilentlyContinue
    }
}
if ($failed) { Write-Host "$failed failed"; exit 1 }
Write-Host 'install checks ok'
