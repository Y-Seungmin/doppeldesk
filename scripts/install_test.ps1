# Checks of install.ps1 that touch nothing of the user's: how it edits a PATH (a string in, a string out), and how
# it reads and writes the value in the registry, on a key of its own that is deleted afterwards. Then, given a
# release zip, an install from it into a temporary folder (PATH left alone), a second install over a running
# doppel, refused zips, and the uninstall; and the same run from a copy of install.ps1 whose operations on the
# folder fail where a check turns a fault on (DOPPEL_TEST_* variables), its PATH a registry key of the test's own.
#   powershell -NoProfile -ExecutionPolicy Bypass -File scripts/install_test.ps1 [-Zip dist\doppeldesk-<v>-windows-x64.zip]
param([string]$Zip)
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

if ($Zip) {
    $zipPath = (Resolve-Path -LiteralPath $Zip).Path
    $work = Join-Path ([IO.Path]::GetTempPath()) ('doppeldesk-install-test-' + [Guid]::NewGuid().ToString('N'))
    New-Item -ItemType Directory -Path $work | Out-Null
    $to = Join-Path $work 'inst'
    # Its errors are read as text: a refused zip is what is checked. One line: a long message wraps mid-word.
    $run = { param($a) $ErrorActionPreference = 'Continue'; (& powershell -NoProfile -ExecutionPolicy Bypass -File $script @a 2>&1 | Out-String) -replace "`r?`n", '' }
    $runFile = { param($file, $a) $ErrorActionPreference = 'Continue'; (& powershell -NoProfile -ExecutionPolicy Bypass -File $file @a 2>&1 | Out-String) -replace "`r?`n", '' }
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
    $faulty = Join-Path $work 'install-faulty.ps1'
    [IO.File]::WriteAllText($faulty, $src, (New-Object Text.UTF8Encoding $true))
    $env:DOPPEL_TEST_LOG = Join-Path $work 'moves.log'
    $setFaults = { param([hashtable]$on)
        foreach ($n in 'MOVES', 'COPY', 'DIR', 'PATH', 'REMOVE') { Remove-Item "Env:DOPPEL_TEST_$n" -ErrorAction SilentlyContinue }
        foreach ($k in $on.Keys) { Set-Item "Env:DOPPEL_TEST_$k" $on[$k] }
        Remove-Item -LiteralPath $env:DOPPEL_TEST_LOG -ErrorAction SilentlyContinue
    }
    New-Item -Path $pathKey | Out-Null
    New-ItemProperty -LiteralPath $pathKey -Name Path -Value 'C:\x' -PropertyType ExpandString | Out-Null
    $onKey = { param($dir) @(([string](Get-Item -LiteralPath $pathKey).GetValue('Path', '', 'DoNotExpandEnvironmentNames')) -split ';') -contains $dir }
    try {
        $out = & $run @('-Zip', $zipPath, '-Dir', $to, '-NoPath')
        Check 'install from the zip' ((Test-Path (Join-Path $to 'doppel.exe')) -and $out -match 'sha256 ok') $true
        $v = & (Join-Path $to 'doppel.exe') --version
        # A doppel that runs: an MCP server waiting on its input, as an agent keeps it.
        $si = New-Object Diagnostics.ProcessStartInfo (Join-Path $to 'doppel.exe'), 'mcp'
        $si.UseShellExecute = $false; $si.RedirectStandardInput = $true; $si.RedirectStandardOutput = $true; $si.CreateNoWindow = $true
        $p = [Diagnostics.Process]::Start($si)
        $out = & $run @('-Zip', $zipPath, '-Dir', $to, '-NoPath')
        Check 'install again over a doppel that runs' ($out -match 'sha256 ok' -and (& (Join-Path $to 'doppel.exe') --version) -eq $v) $true
        $held = -not $p.HasExited -and (Test-Path (Join-Path $to 'doppel.old.exe'))
        Check 'the running one was moved aside' $held $true
        $p.Kill(); $p.WaitForExit()
        Copy-Item -LiteralPath $zipPath (Join-Path $work 'bad.zip')
        Set-Content -LiteralPath (Join-Path $work 'bad.zip.sha256') ('0' * 64 + '  bad.zip')
        $out = & $run @('-Zip', (Join-Path $work 'bad.zip'), '-Dir', (Join-Path $work 'no'), '-NoPath')
        Check 'a zip that does not match its .sha256 is not installed' ($out -match 'checksum mismatch' -and -not (Test-Path (Join-Path $work 'no'))) $true
        Copy-Item -LiteralPath $zipPath (Join-Path $work 'nosum.zip')
        $out = & $run @('-Zip', (Join-Path $work 'nosum.zip'), '-Dir', (Join-Path $work 'no'), '-NoPath')
        Check 'a zip with no .sha256 is not installed' ($out -match 'is missing' -and -not (Test-Path (Join-Path $work 'no'))) $true
        # A zip that is not exactly the release's files is refused, even with its checksum: without the helper,
        # or with a folder by its name.
        $remake = { param($name, $change)
            $part = Join-Path $work $name
            Expand-Archive -LiteralPath $zipPath -DestinationPath $part
            & $change (Get-ChildItem -LiteralPath $part -Directory)[0].FullName
            $z = Join-Path $work "$name.zip"
            Compress-Archive -Path (Join-Path $part '*') -DestinationPath $z
            Set-Content -LiteralPath "$z.sha256" ((Get-FileHash -LiteralPath $z).Hash.ToLowerInvariant() + "  $name.zip")
            $z
        }
        $noGuest = & $remake 'noguest' { param($r) Remove-Item -LiteralPath (Join-Path $r 'doppel-guest.exe') }
        $out = & $run @('-Zip', $noGuest, '-Dir', (Join-Path $work 'no'), '-NoPath')
        Check 'a zip without doppel-guest.exe is not installed' ($out -match 'missing: doppel-guest.exe' -and -not (Test-Path (Join-Path $work 'no'))) $true
        $dirGuest = & $remake 'dirguest' { param($r) Remove-Item -LiteralPath (Join-Path $r 'doppel-guest.exe'); New-Item -ItemType Directory (Join-Path $r 'doppel-guest.exe') | Out-Null; Set-Content (Join-Path $r 'doppel-guest.exe\x.txt') 'x' }
        $out = & $run @('-Zip', $dirGuest, '-Dir', (Join-Path $work 'no'), '-NoPath')
        Check 'a zip with a folder named doppel-guest.exe is not installed' ($out -match 'missing: doppel-guest.exe' -and -not (Test-Path (Join-Path $work 'no'))) $true

        # A folder that holds anything not doppeldesk's is not touched, by an install or the uninstall.
        $refused = { param($what, $dir, $a) $o = & $run $a; Check $what ($o -match 'holds what is not doppeldesk' -and (Test-Path -LiteralPath $dir)) $true }
        Set-Content -LiteralPath (Join-Path $to 'README.old.md') 'mine'
        $before = (Get-FileHash (Join-Path $to 'doppel.exe')).Hash
        & $refused 'an install into a folder with a file of the person''s in it changes nothing' $to @('-Zip', $zipPath, '-Dir', $to, '-NoPath')
        & $refused 'nor does the uninstall' $to @('-Uninstall', '-Dir', $to, '-NoPath')
        Check '(the file and the install are as they were)' ((Get-Content (Join-Path $to 'README.old.md')) -eq 'mine' -and (Get-FileHash (Join-Path $to 'doppel.exe')).Hash -eq $before) $true
        Remove-Item -LiteralPath (Join-Path $to 'README.old.md')
        $mine = Join-Path $work 'mine'
        New-Item -ItemType Directory -Path (Join-Path $mine 'doppeldesk') | Out-Null
        Set-Content -LiteralPath (Join-Path $mine 'doppeldesk\SKILL.md') 'mine'
        Remove-Item -LiteralPath (Join-Path $to 'skills') -Recurse
        New-Item -ItemType Junction -Path (Join-Path $to 'skills') -Target $mine | Out-Null
        # What is under the junction is not even looked at: its target is one this user cannot list.
        $me = '*' + [Security.Principal.WindowsIdentity]::GetCurrent().User.Value
        & icacls $mine /deny "${me}:(RD)" | Out-Null
        $denied = $LASTEXITCODE -eq 0 -and $(try { [void][IO.Directory]::GetFileSystemEntries($mine); $false } catch { $_.Exception.InnerException -is [UnauthorizedAccessException] })
        Check '(the junction''s target cannot be listed by this user, as the next checks need)' $denied $true
        try {
            & $refused 'a folder with a junction in it is not touched' $to @('-Zip', $zipPath, '-Dir', $to, '-NoPath')
            Check '(nothing written through the junction)' ((Get-Content (Join-Path $mine 'doppeldesk\SKILL.md')) -eq 'mine') $true
            & $refused 'nor removed through it' $to @('-Uninstall', '-Dir', $to, '-NoPath')
            Check '(nothing removed through the junction)' (Test-Path (Join-Path $mine 'doppeldesk\SKILL.md')) $true
        } finally { & icacls $mine /remove:d $me | Out-Null }
        [IO.Directory]::Delete((Join-Path $to 'skills'))
        $odd = Join-Path $work 'odd'
        New-Item -ItemType Directory -Path (Join-Path $odd 'doppel.exe') | Out-Null
        & $refused 'a folder named doppel.exe in the way is not installed into' $odd @('-Zip', $zipPath, '-Dir', $odd, '-NoPath')
        Set-Content -LiteralPath (Join-Path $mine 'notes.txt') 'mine'
        & $refused 'uninstall of a folder that is not an install refuses' $mine @('-Uninstall', '-Dir', $mine, '-NoPath')

        # The programs go in as a pair (the ones there made different from the release's, to tell them apart).
        # When the second new one cannot be written (a copy left by an install that was stopped is held open), the
        # old pair is as it was.
        $exes = @('doppel.exe', 'doppel-guest.exe')
        foreach ($e in $exes) { [IO.File]::AppendAllText((Join-Path $to $e), 'old') }
        $sums = { ($exes | ForEach-Object { (Get-FileHash -LiteralPath (Join-Path $to $_)).Hash }) -join ' ' }
        $before = & $sums
        $lock = [IO.File]::Open((Join-Path $to 'doppel-guest.new.exe'), 'OpenOrCreate', 'ReadWrite', 'None')
        try { $out = & $run @('-Zip', $zipPath, '-Dir', $to, '-NoPath') } finally { $lock.Close() }
        Check 'a copy left by a stopped install, held open, stops the run; the old pair is as it was' ($out -match 'writing the new programs failed' -and (& $sums) -eq $before -and -not (Test-Path (Join-Path $to 'doppel.new.exe'))) $true
        # When an old one cannot be moved aside (held open), the one moved already is put back.
        $lock = [IO.File]::Open((Join-Path $to 'doppel-guest.exe'), 'Open', 'Read', 'Read')
        try { $out = & $run @('-Zip', $zipPath, '-Dir', $to, '-NoPath') } finally { $lock.Close() }
        Check 'an old program that cannot be moved aside: the old pair is back' ($out -match 'putting the programs in place failed' -and (& $sums) -eq $before -and -not (Test-Path (Join-Path $to 'doppel.old.exe')) -and -not (Test-Path (Join-Path $to 'doppel-guest.new.exe'))) $true

        # The uninstall removes the folder; a folder given relative to where the script runs is made full.
        Start-Sleep -Milliseconds 500
        $out = & $run @('-Zip', $zipPath, '-Dir', $to, '-NoPath')
        # An uninstall that stops part way (a file held open) leaves the folder's mark, so the next one finishes it.
        $lock = [IO.File]::Open((Join-Path $to 'THIRD-PARTY-NOTICES.txt'), 'Open', 'Read', 'Read')
        try { $out = & $run @('-Uninstall', '-Dir', $to, '-NoPath') } finally { $lock.Close() }
        Check 'an uninstall that stops part way leaves the mark (the programs, removed first, are gone)' ($out -match 'removing the files failed' -and -not (Test-Path (Join-Path $to 'doppel.exe')) -and (Test-Path (Join-Path $to 'THIRD-PARTY-NOTICES.txt')) -and (Test-Path (Join-Path $to '.doppeldesk'))) $true
        $out = & $run @('-Uninstall', '-Dir', $to, '-NoPath')
        Check 'uninstall removes the install and its folder, and says nothing of PATH it did not touch' ((-not (Test-Path $to)) -and $out -notmatch 'from your PATH') $true
        # Relative to where PowerShell is, not to the process's working folder (run in one session that moves).
        # The paths reach that session in variables, so a quote in one (O'Brien) is only a character.
        $quoted = Join-Path $work "O'Brien"
        New-Item -ItemType Directory -Path $quoted | Out-Null
        Copy-Item -LiteralPath $zipPath -Destination $quoted
        Copy-Item -LiteralPath "$zipPath.sha256" -Destination $quoted
        $env:DOPPEL_TEST_ZIP = Join-Path $quoted (Split-Path $zipPath -Leaf)
        $env:DOPPEL_TEST_SCRIPT = $script
        $inSession = { param($where, $dir)
            $env:DOPPEL_TEST_WHERE = $where; $env:DOPPEL_TEST_DIRARG = $dir
            $sb = 'Set-Location -LiteralPath $env:DOPPEL_TEST_WHERE; & ([scriptblock]::Create((Get-Content -Raw -LiteralPath $env:DOPPEL_TEST_SCRIPT))) -Zip $env:DOPPEL_TEST_ZIP -Dir "$env:DOPPEL_TEST_DIRARG" -NoPath'
            & { $ErrorActionPreference = 'Continue'; (& powershell -NoProfile -ExecutionPolicy Bypass -Command $sb 2>&1 | Out-String) -replace "`r?`n", '' }
        }
        $out = & $inSession $work '.\rel'
        Check 'a relative -Dir is where PowerShell is (the zip in a folder with a quote in its name)' ($out -match [regex]::Escape("Installed to $(Join-Path $work 'rel')")) $true
        # A '%' is looked for in the full path, the folder PowerShell is in too.
        $pct = Join-Path $work '%DOPPEL_TEST_X%'
        New-Item -ItemType Directory -Path $pct | Out-Null
        $out = & $inSession $pct '.\doppeldesk'
        Check 'a relative -Dir in a folder with a % in its name is refused' ($out -match "has a '%' in it" -and -not (Test-Path -LiteralPath (Join-Path $pct 'doppeldesk'))) $true
        # An empty -Dir is not the folder PowerShell is in, and a drive's root is not a folder to install to.
        $out = & $inSession $quoted ''
        Check 'an empty -Dir is refused' ($out -match '-Dir is empty' -and -not (Test-Path -LiteralPath (Join-Path $quoted '.doppeldesk'))) $true
        $out = & $run @('-Zip', $zipPath, '-Dir', [IO.Path]::GetPathRoot($work), '-NoPath')
        Check 'a drive''s root is refused' ($out -match 'root of a drive') $true
        $out = & $run @('-Zip', $zipPath, '-Dir', (Join-Path $work 'a;b'), '-NoPath')
        Check 'a -Dir with a semicolon is refused' ($out -match "has a ';' in it" -and -not (Test-Path -LiteralPath (Join-Path $work 'a;b'))) $true
        # A folder of the person's that holds only a file by one of the release's names is not an install.
        $readme = Join-Path $work 'readme-only'
        New-Item -ItemType Directory -Path $readme | Out-Null
        Set-Content -LiteralPath (Join-Path $readme 'README.md') 'mine'
        $out = & $run @('-Zip', $zipPath, '-Dir', $readme, '-NoPath')
        Check 'a folder with only a README.md of the person''s is not installed into' ($out -match 'has no doppeldesk mark' -and (Get-Content (Join-Path $readme 'README.md')) -eq 'mine') $true
        # What an uninstall that did not finish left (doppel.exe gone, the rest there) is taken by the next one.
        $half = Join-Path $work 'half'
        $out = & $run @('-Zip', $zipPath, '-Dir', $half, '-NoPath')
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
        $out = & $run @('-Zip', $zipPath, '-Dir', 'HKCU:\Software\doppeldesk-install-test-no', '-NoPath')
        Check 'a registry -Dir is refused' ($out -match 'must be a folder on disk' -and -not (Test-Path 'HKCU:\Software\doppeldesk-install-test-no')) $true
        $out = & $run @('-Zip', $zipPath, '-Dir', (Join-Path $work '%TEMP%x'), '-NoPath')
        Check 'a -Dir with %VARIABLES% is refused' ($out -match "has a '%' in it" -and -not (Test-Path -LiteralPath (Join-Path $work '%TEMP%x'))) $true
        # A zip with something beside its folder is refused.
        $beside = Join-Path $work 'beside'
        Expand-Archive -LiteralPath $zipPath -DestinationPath $beside
        Set-Content -LiteralPath (Join-Path $beside 'extra.txt') 'x'
        $bz = Join-Path $work 'beside.zip'
        Compress-Archive -Path (Join-Path $beside '*') -DestinationPath $bz
        Set-Content -LiteralPath "$bz.sha256" ((Get-FileHash -LiteralPath $bz).Hash.ToLowerInvariant() + '  beside.zip')
        $out = & $run @('-Zip', $bz, '-Dir', (Join-Path $work 'no'), '-NoPath')
        Check 'a zip with a file beside its folder is not installed' ($out -match 'one folder at its top' -and -not (Test-Path (Join-Path $work 'no'))) $true
        # Nor one with a folder this installer does not know, even empty; a .sha256 with spaces first is read.
        $emptyDir = & $remake 'emptydir' { param($r) New-Item -ItemType Directory (Join-Path $r 'extra') | Out-Null }
        $out = & $run @('-Zip', $emptyDir, '-Dir', (Join-Path $work 'no'), '-NoPath')
        Check 'a zip with an empty folder it does not know is not installed' ($out -match 'not known: extra' -and -not (Test-Path (Join-Path $work 'no'))) $true
        $spaced = Join-Path $work 'spaced.zip'
        Copy-Item -LiteralPath $zipPath -Destination $spaced
        Set-Content -LiteralPath "$spaced.sha256" ('  ' + (Get-FileHash -LiteralPath $spaced).Hash.ToLowerInvariant() + '  spaced.zip')
        $out = & $run @('-Zip', $spaced, '-Dir', (Join-Path $work 'spaced'), '-NoPath')
        Check 'a .sha256 with spaces before the sum is read' ($out -match 'sha256 ok' -and (Test-Path (Join-Path $work 'spaced\doppel.exe'))) $true
        # The zip's entries are read as they are written: top/./README.md is not README.md.
        Add-Type -AssemblyName System.IO.Compression, System.IO.Compression.FileSystem
        $dotted = Join-Path $work 'dotted.zip'
        Copy-Item -LiteralPath $zipPath -Destination $dotted
        $za = [IO.Compression.ZipFile]::Open($dotted, 'Update')
        try {
            $readmeEntry = @($za.Entries | Where-Object { $_.FullName -like '*/README.md' -or $_.FullName -like '*\README.md' })[0]
            $topName = $readmeEntry.FullName.Substring(0, $readmeEntry.FullName.Length - 'README.md'.Length)
            $copyEntry = $za.CreateEntry($topName + './README.md')
            $in = $readmeEntry.Open(); $outStream = $copyEntry.Open(); $in.CopyTo($outStream); $outStream.Dispose(); $in.Dispose()
            $readmeEntry.Delete()
        } finally { $za.Dispose() }
        Set-Content -LiteralPath "$dotted.sha256" ((Get-FileHash -LiteralPath $dotted).Hash.ToLowerInvariant() + '  dotted.zip')
        $out = & $run @('-Zip', $dotted, '-Dir', (Join-Path $work 'no'), '-NoPath')
        Check 'a zip entry top/./README.md is not taken for README.md' ($out -match 'missing: README.md' -and -not (Test-Path (Join-Path $work 'no'))) $true
        # A name twice in the zip is refused (unpacking would keep one of the two).
        $twice = Join-Path $work 'twice.zip'
        Copy-Item -LiteralPath $zipPath -Destination $twice
        $za = [IO.Compression.ZipFile]::Open($twice, 'Update')
        try {
            $readmeEntry = @($za.Entries | Where-Object { $_.FullName -like '*/README.md' -or $_.FullName -like '*\README.md' })[0]
            $second = $za.CreateEntry($readmeEntry.FullName)
            $w = New-Object IO.StreamWriter $second.Open(); $w.Write('another README'); $w.Dispose()
        } finally { $za.Dispose() }
        Set-Content -LiteralPath "$twice.sha256" ((Get-FileHash -LiteralPath $twice).Hash.ToLowerInvariant() + '  twice.zip')
        $out = & $run @('-Zip', $twice, '-Dir', (Join-Path $work 'no'), '-NoPath')
        Check 'a zip with a name twice in it is not installed' ($out -match 'README.md \(twice\)' -and -not (Test-Path (Join-Path $work 'no'))) $true
        # A .doppeldesk with something in it is not doppeldesk's mark: a folder with it and a README.md is the person's.
        $notMark = Join-Path $work 'notmark'
        New-Item -ItemType Directory -Path $notMark | Out-Null
        Set-Content -LiteralPath (Join-Path $notMark '.doppeldesk') 'mine'
        Set-Content -LiteralPath (Join-Path $notMark 'README.md') 'mine'
        $out = & $run @('-Zip', $zipPath, '-Dir', $notMark, '-NoPath')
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
        try { $out = & $run @('-Zip', $zipPath, '-Dir', (Join-Path $work 'reg'), '-NoPath', '-Codex') } finally { $env:PATH = $pathBefore }
        Check 'a registration that writes an error and sets no exit code is told as failed' ($out -match 'this did not work: codex' -and (Test-Path (Join-Path $work 'reg\doppel.exe'))) $true
        $native = Join-Path $work 'nativebin'
        New-Item -ItemType Directory -Path $native | Out-Null
        Set-Content -LiteralPath (Join-Path $native 'codex.cmd') "@echo a line on stderr 1>&2`r`n@exit /b 0"
        $env:DOPPEL_TEST_NATIVE = $native
        $env:DOPPEL_TEST_REGDIR = Join-Path $work 'reg2'
        # Run as `irm | iex` would, its output taken with 2>&1 (piped: only then does PowerShell 5.1 make a program's
        # stderr lines errors).
        $sb = '$env:PATH = $env:DOPPEL_TEST_NATIVE + [IO.Path]::PathSeparator + $env:PATH; & ([scriptblock]::Create((Get-Content -Raw -LiteralPath $env:DOPPEL_TEST_SCRIPT))) -Zip $env:DOPPEL_TEST_ZIP -Dir $env:DOPPEL_TEST_REGDIR -NoPath -Codex 2>&1 | Out-String'
        $out = (& { $ErrorActionPreference = 'Continue'; & powershell -NoProfile -ExecutionPolicy Bypass -Command $sb 2>&1 | Out-String }) -replace "`r?`n", ''
        Check 'a program that writes a line on stderr and ends with 0, the output redirected: not a failure' ($out -match 'Installed to' -and $out -notmatch 'did not work') $true
        # A skill folder marked read-only is removed too.
        $ro = Join-Path $work 'ro'
        $null = & $run @('-Zip', $zipPath, '-Dir', $ro, '-NoPath')
        (Get-Item -LiteralPath (Join-Path $ro 'skills\doppeldesk')).Attributes = 'Directory, ReadOnly'
        $out = & $run @('-Uninstall', '-Dir', $ro, '-NoPath')
        Check 'uninstall takes a skill folder marked read-only' (-not (Test-Path -LiteralPath $ro)) $true
        # A folder that tells case apart may hold SKILLS: not the release's skills, so not doppeldesk's.
        $cased = Join-Path $work 'cased'
        $null = & $run @('-Zip', $zipPath, '-Dir', $cased, '-NoPath')
        Rename-Item -LiteralPath (Join-Path $cased 'skills') 'skills-x'
        Rename-Item -LiteralPath (Join-Path $cased 'skills-x') 'SKILLS'
        Set-Content -LiteralPath (Join-Path $cased 'SKILLS\notes.txt') 'mine'
        & $refused 'a folder SKILLS (not skills) is not doppeldesk''s: no install into it' $cased @('-Zip', $zipPath, '-Dir', $cased, '-NoPath')
        & $refused 'nor an uninstall of it' $cased @('-Uninstall', '-Dir', $cased, '-NoPath')
        Check '(its file is as it was)' ((Get-Content (Join-Path $cased 'SKILLS\notes.txt')) -eq 'mine') $true

        # Faults where a step can fail (docs/design/install-redesign-neon.md, steps I1..I10, RB1..RB4, U1..U7).
        Expand-Archive -LiteralPath $zipPath -DestinationPath (Join-Path $work 'ref')
        $refDir = (Get-ChildItem -LiteralPath (Join-Path $work 'ref') -Directory)[0].FullName
        $hashOf = { param($dir, $name) $f = Join-Path $dir $name; if (Test-Path -LiteralPath $f) { (Get-FileHash -LiteralPath $f).Hash } else { 'none' } }
        $pair = { param($dir) "$(& $hashOf $dir 'doppel.exe') $(& $hashOf $dir 'doppel-guest.exe')" }
        $newPair = & $pair $refDir
        $leftover = { param($dir) @('doppel.old.exe', 'doppel-guest.old.exe', 'doppel.new.exe', 'doppel-guest.new.exe' | Where-Object { Test-Path -LiteralPath (Join-Path $dir $_) }) }
        $makeOld = { param($dir) foreach ($e in 'doppel.exe', 'doppel-guest.exe') { [IO.File]::AppendAllText((Join-Path $dir $e), 'old') } }
        $release = @('doppel.exe', 'doppel-guest.exe', 'README.md', 'LICENSE', 'THIRD-PARTY-NOTICES.txt', 'skills\doppeldesk\SKILL.md')
        $names = { param($dir) (@(Get-ChildItem -LiteralPath $dir -Force | ForEach-Object Name | Sort-Object) -join ',') }

        # I6 and RB1..RB4: over an install made different (so the two releases can be told apart), each of the four
        # renames fails once: the old pair is back, the helper put back before doppel.exe, nothing left beside.
        $up = Join-Path $work 'up'
        $null = & $run @('-Zip', $zipPath, '-Dir', $up, '-NoPath')
        & $makeOld $up
        $oldPair = & $pair $up
        foreach ($n in 1..4) {
            & $setFaults @{ MOVES = "$n" }
            $out = & $runFile $faulty @('-Zip', $zipPath, '-Dir', $up, '-NoPath')
            $moves = @(Get-Content -LiteralPath $env:DOPPEL_TEST_LOG)
            $first = { param($like) for ($i = 0; $i -lt $moves.Count; $i++) { if ($moves[$i] -like $like) { return $i } }; -1 }
            $helperBack, $mainBack = (& $first '* doppel-guest.old.exe -> doppel-guest.exe'), (& $first '* doppel.old.exe -> doppel.exe')
            $order = $n -lt 3 -or ($helperBack -ge 0 -and $mainBack -gt $helperBack)
            Check "rename $n of 4 fails: the old pair is back, the helper first ($($moves -join '; '))" ($out -match 'putting the programs in place failed' -and (& $pair $up) -eq $oldPair -and -not (& $leftover $up) -and $order) $true
        }
        # RB1, RB2: the last rename fails and an undo too (the new helper's way out, or the old helper's way back):
        # doppel.exe is not there at all, never beside a helper of another release; the install or the uninstall
        # run again finishes.
        foreach ($case in @(@{ moves = '4,5'; then = 'install' }, @{ moves = '4,6'; then = 'uninstall' })) {
            & $setFaults @{ MOVES = $case.moves }
            $out = & $runFile $faulty @('-Zip', $zipPath, '-Dir', $up, '-NoPath')
            $closed = $out -match 'then putting the old ones back.*doppel.exe is not in the folder now' -and -not (Test-Path -LiteralPath (Join-Path $up 'doppel.exe'))
            & $setFaults @{}
            if ($case.then -eq 'install') {
                $null = & $run @('-Zip', $zipPath, '-Dir', $up, '-NoPath')
                $after = (& $pair $up) -eq $newPair -and -not (& $leftover $up)
                & $makeOld $up
            } else {
                $null = & $run @('-Uninstall', '-Dir', $up, '-NoPath')
                $after = -not (Test-Path -LiteralPath $up)
            }
            Check "renames $($case.moves) fail: no doppel.exe is left, and the $($case.then) run again finishes" ($closed -and $after) $true
        }
        # I4/I5 over an install: the second new program cannot be written: the old pair is as it was, no copy left.
        $null = & $run @('-Zip', $zipPath, '-Dir', $up, '-NoPath')
        & $makeOld $up
        & $setFaults @{ COPY = '*doppel-guest.new.exe' }
        $out = & $runFile $faulty @('-Zip', $zipPath, '-Dir', $up, '-NoPath')
        Check 'over an install, the second new program cannot be written: the old pair is as it was' ($out -match 'writing the new programs failed' -and (& $pair $up) -eq $oldPair -and -not (& $leftover $up)) $true
        # I4: a copy left by an earlier run, and an old copy still in use: the run stops, and does not take away
        # what it did not write.
        Set-Content -LiteralPath (Join-Path $up 'doppel-guest.new.exe') 'left'
        Set-Content -LiteralPath (Join-Path $up 'doppel.old.exe') 'in use'
        & $setFaults @{}
        $lock = [IO.File]::Open((Join-Path $up 'doppel.old.exe'), 'Open', 'Read', 'Read')
        try { $out = & $run @('-Zip', $zipPath, '-Dir', $up, '-NoPath') } finally { $lock.Close() }
        Check 'an old copy in use stops the run, and the copy it did not write stays' ($out -match 'doppel.old.exe could not be removed' -and (Get-Content (Join-Path $up 'doppel-guest.new.exe')) -eq 'left' -and (& $pair $up) -eq $oldPair) $true
        Remove-Item -LiteralPath (Join-Path $up 'doppel-guest.new.exe'), (Join-Path $up 'doppel.old.exe')
        # RB on a new folder: the new doppel.exe cannot be put in: nothing was installed, and the folder is gone again.
        $first = Join-Path $work 'first'
        & $setFaults @{ MOVES = '2' }
        $out = & $runFile $faulty @('-Zip', $zipPath, '-Dir', $first, '-NoPath')
        Check 'a new folder whose doppel.exe cannot be put in: nothing installed, the folder gone again' ($out -match 'putting the programs in place failed' -and -not (Test-Path -LiteralPath $first)) $true
        # The undo cannot remove a copy it wrote: the mark stays (the folder is still doppeldesk's) and the next
        # run finishes.
        $stuck = Join-Path $work 'stuck'
        & $setFaults @{ COPY = '*doppel-guest.new.exe'; REMOVE = '*doppel.new.exe' }
        $out = & $runFile $faulty @('-Zip', $zipPath, '-Dir', $stuck, '-NoPath')
        $kept = (Test-Path (Join-Path $stuck '.doppeldesk')) -and (Test-Path (Join-Path $stuck 'doppel.new.exe'))
        & $setFaults @{}
        $firstIn = & $run @('-Zip', $zipPath, '-Dir', $stuck, '-NoPath')
        Check 'the undo cannot remove its copy: the mark stays and the next run installs' ($kept -and (& $pair $stuck) -eq $newPair -and -not (& $leftover $stuck)) $true
        # 8R #7: the closing sentence: after an install over one, agents are told to restart; not after a new one.
        $again = & $run @('-Zip', $zipPath, '-Dir', $stuck, '-NoPath')
        Check 'over an install the agents are told to restart; a new install does not say so' ($again -match 'once they are restarted' -and $firstIn -notmatch 'once they are restarted') $true
        # I3..I5: a new program that cannot be written, to a new folder and to an empty one: gone again, or empty.
        $fresh = Join-Path $work 'fresh'
        & $setFaults @{ COPY = '*doppel-guest.new.exe' }
        $out = & $runFile $faulty @('-Zip', $zipPath, '-Dir', $fresh, '-NoPath')
        $gone = $out -match 'writing the new programs failed' -and -not (Test-Path -LiteralPath $fresh)
        New-Item -ItemType Directory -Path $fresh | Out-Null
        $out = & $runFile $faulty @('-Zip', $zipPath, '-Dir', $fresh, '-NoPath')
        Check 'a new program that cannot be written: a new folder is gone again, an empty one left empty' ($gone -and $out -match 'writing the new programs failed' -and (& $names $fresh) -eq '') $true
        # I7: another file that cannot be written: the new pair and the mark are there, PATH not yet; run again,
        # all of it and PATH (the test's key).
        & $setFaults @{ COPY = '*SKILL.md' }
        $out = & $runFile $faulty @('-Zip', $zipPath, '-Dir', $fresh)
        $half = $out -match 'writing the other files failed' -and (& $pair $fresh) -eq $newPair -and (Test-Path (Join-Path $fresh '.doppeldesk')) -and -not (& $onKey $fresh)
        & $setFaults @{}
        $out = & $runFile $faulty @('-Zip', $zipPath, '-Dir', $fresh)
        $toldOk = $out -match 'terminals opened from now on find it' -and $out -notmatch 'see the warning'
        Check 'PATH changed: the message says new terminals find it' $toldOk $true
        Check 'another file cannot be written: the new pair is in, PATH not; run again, all of it' ($half -and (Test-Path (Join-Path $fresh 'skills\doppeldesk\SKILL.md')) -and (& $onKey $fresh)) $true
        # U3: doppel.exe in use: the install and PATH are as they were.
        $lock = [IO.File]::Open((Join-Path $fresh 'doppel.exe'), 'Open', 'Read', 'Read')
        try { $out = & $runFile $faulty @('-Uninstall', '-Dir', $fresh) } finally { $lock.Close() }
        Check 'uninstall with doppel.exe in use: the install and PATH are as they were' ($out -match 'removing the files failed' -and @($release | Where-Object { -not (Test-Path (Join-Path $fresh $_)) }).Count -eq 0 -and (& $onKey $fresh)) $true
        # U4: another file in use: the programs are gone, the mark and PATH stay.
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
        # A folder where the zip was unpacked by hand (no mark): not taken by an install or the uninstall; with an
        # empty .doppeldesk put in by hand, both take it. One with a .doppeldesk with something in it is the person's.
        $byHand = Join-Path $work 'byhand'
        Expand-Archive -LiteralPath $zipPath -DestinationPath (Join-Path $work 'byhand-x')
        Move-Item -LiteralPath (Get-ChildItem -LiteralPath (Join-Path $work 'byhand-x') -Directory)[0].FullName -Destination $byHand
        $noInstall = (& $run @('-Zip', $zipPath, '-Dir', $byHand, '-NoPath')) -match 'has no doppeldesk mark'
        $noUninstall = (& $run @('-Uninstall', '-Dir', $byHand, '-NoPath')) -match 'not taken for an install'
        Set-Content -LiteralPath (Join-Path $byHand '.doppeldesk') 'notes of mine'
        & $refused 'a folder unpacked by hand with a .doppeldesk of the person''s: no install' $byHand @('-Zip', $zipPath, '-Dir', $byHand, '-NoPath')
        & $refused 'nor uninstall (its .doppeldesk stays)' $byHand @('-Uninstall', '-Dir', $byHand, '-NoPath')
        $memo = (Get-Content (Join-Path $byHand '.doppeldesk')) -eq 'notes of mine'
        Set-Content -LiteralPath (Join-Path $byHand '.doppeldesk') '' -NoNewline
        $taken = (& $run @('-Zip', $zipPath, '-Dir', $byHand, '-NoPath')) -match 'sha256 ok' -and (& $pair $byHand) -eq $newPair
        $null = & $run @('-Uninstall', '-Dir', $byHand, '-NoPath')
        Check 'a folder unpacked by hand: refused without the mark, taken with an empty one put in by hand' ($noInstall -and $noUninstall -and $memo -and $taken -and -not (Test-Path -LiteralPath $byHand)) $true
    } finally {
        & $setFaults @{}
        Remove-Item -LiteralPath $pathKey -Recurse -Force -ErrorAction SilentlyContinue
        Remove-Item -LiteralPath $work -Recurse -Force -ErrorAction SilentlyContinue
    }
}
if ($failed) { Write-Host "$failed failed"; exit 1 }
Write-Host 'install checks ok'
