# Checks of install.ps1 that touch nothing of the user's: how it edits a PATH (a string in, a string out), and how
# it reads and writes the value in the registry, on a key of its own that is deleted afterwards. Then, given a
# release zip, an install from it into a temporary folder (PATH left alone), a second install over a running
# doppel, refused zips, and the uninstall.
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
Check 'there as %VARIABLE%: nothing changes' (Edit-PathList '%DOPPEL_TEST_HOME%\AppData\Local\Programs\doppeldesk;C:\x' $d $true) '%DOPPEL_TEST_HOME%\AppData\Local\Programs\doppeldesk;C:\x'
Check 'other entries stay as written (%VARIABLE%, quotes, empty ones)' (Edit-PathList '%SystemRoot%\x;;"C:\a b"' $d $true) "%SystemRoot%\x;;`"C:\a b`";$d"
Check 'a folder that only begins the same is another folder' (Edit-PathList "${d}2" $d $true) "${d}2;$d"
# Removed
Check 'remove: only that entry goes' (Edit-PathList "C:\x;$d;C:\y" $d $false) 'C:\x;C:\y'
Check 'remove: every way it is written' (Edit-PathList "$d\;C:\x;`"$d`";%DOPPEL_TEST_HOME%\AppData\Local\Programs\DoppelDesk" $d $false) 'C:\x'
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
    # Its errors are read as text: a refused zip is what is checked.
    $run = { param($a) $ErrorActionPreference = 'Continue'; & powershell -NoProfile -ExecutionPolicy Bypass -File $script @a 2>&1 | Out-String }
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
        Check 'a new program that cannot be written leaves the old pair as it was' ($out -match 'is as it was' -and (& $sums) -eq $before -and -not (Test-Path (Join-Path $to 'doppel.new.exe'))) $true
        # When an old one cannot be moved aside (held open), the one moved already is put back.
        $lock = [IO.File]::Open((Join-Path $to 'doppel-guest.exe'), 'Open', 'Read', 'Read')
        try { $out = & $run @('-Zip', $zipPath, '-Dir', $to, '-NoPath') } finally { $lock.Close() }
        Check 'an old program that cannot be moved aside: the old pair is back' ($out -match 'back in its place' -and (& $sums) -eq $before -and -not (Test-Path (Join-Path $to 'doppel.old.exe')) -and -not (Test-Path (Join-Path $to 'doppel-guest.new.exe'))) $true

        # The uninstall removes the folder; a folder given relative to where the script runs is made full.
        Start-Sleep -Milliseconds 500
        $out = & $run @('-Zip', $zipPath, '-Dir', $to, '-NoPath')
        # An uninstall that stops part way (a file held open) leaves the programs, so the next one finishes it.
        $lock = [IO.File]::Open((Join-Path $to 'THIRD-PARTY-NOTICES.txt'), 'Open', 'Read', 'Read')
        try { $out = & $run @('-Uninstall', '-Dir', $to, '-NoPath') } finally { $lock.Close() }
        Check 'an uninstall that stops part way leaves the programs' ($out -match 'could not remove all' -and (Test-Path (Join-Path $to 'doppel.exe')) -and (Test-Path (Join-Path $to 'doppel-guest.exe'))) $true
        $out = & $run @('-Uninstall', '-Dir', $to, '-NoPath')
        Check 'uninstall removes the install and its folder, and says nothing of PATH it did not touch' ((-not (Test-Path $to)) -and $out -notmatch 'from your PATH') $true
        # Relative to where PowerShell is, not to the process's working folder (run in one session that moves).
        $sb = "Set-Location -LiteralPath '$work'; & ([scriptblock]::Create((Get-Content -Raw -LiteralPath '$script'))) -Zip '$zipPath' -Dir '.\rel' -NoPath"
        $out = & { $ErrorActionPreference = 'Continue'; & powershell -NoProfile -ExecutionPolicy Bypass -Command $sb 2>&1 | Out-String }
        Check 'a relative -Dir is where PowerShell is' ($out -match [regex]::Escape("Installed to $(Join-Path $work 'rel')")) $true
        # A '%' is looked for in the full path, the folder PowerShell is in too.
        $pct = Join-Path $work '%DOPPEL_TEST_X%'
        New-Item -ItemType Directory -Path $pct | Out-Null
        $sb = "Set-Location -LiteralPath '$pct'; & ([scriptblock]::Create((Get-Content -Raw -LiteralPath '$script'))) -Zip '$zipPath' -Dir '.\doppeldesk' -NoPath"
        $out = & { $ErrorActionPreference = 'Continue'; & powershell -NoProfile -ExecutionPolicy Bypass -Command $sb 2>&1 | Out-String }
        Check 'a relative -Dir in a folder with a % in its name is refused' ($out -match "has a '%' in it" -and -not (Test-Path -LiteralPath (Join-Path $pct 'doppeldesk'))) $true
        $out = & $run @('-Zip', $zipPath, '-Dir', (Join-Path $work 'a;b'), '-NoPath')
        Check 'a -Dir with a semicolon is refused' ($out -match "has a ';' in it" -and -not (Test-Path -LiteralPath (Join-Path $work 'a;b'))) $true
        # A folder of the person's that holds only a file by one of the release's names is not an install.
        $readme = Join-Path $work 'readme-only'
        New-Item -ItemType Directory -Path $readme | Out-Null
        Set-Content -LiteralPath (Join-Path $readme 'README.md') 'mine'
        $out = & $run @('-Zip', $zipPath, '-Dir', $readme, '-NoPath')
        Check 'a folder with only a README.md of the person''s is not installed into' ($out -match 'holds no doppel.exe' -and (Get-Content (Join-Path $readme 'README.md')) -eq 'mine') $true
        # What an uninstall that did not finish left (doppel.exe gone, the rest there) is taken by the next one.
        $half = Join-Path $work 'half'
        $out = & $run @('-Zip', $zipPath, '-Dir', $half, '-NoPath')
        Remove-Item -LiteralPath (Join-Path $half 'doppel.exe')
        $out = & $run @('-Uninstall', '-Dir', $half, '-NoPath')
        Check 'an uninstall that did not finish can be run again' (Test-Path -LiteralPath $half) $false
        # The uninstall does not take a folder of the person's that holds only files by the release's other names.
        $out = & $run @('-Uninstall', '-Dir', $readme, '-NoPath')
        Check 'uninstall of a folder with only a README.md of the person''s refuses' ($out -match 'holds no doppel.exe or doppel-guest.exe' -and (Test-Path -LiteralPath (Join-Path $readme 'README.md'))) $true
        # Nor an empty folder.
        $empty = Join-Path $work 'empty'
        New-Item -ItemType Directory -Path $empty | Out-Null
        $out = & $run @('-Uninstall', '-Dir', $empty, '-NoPath')
        Check 'uninstall of an empty folder refuses' ($out -match 'holds no doppel.exe or doppel-guest.exe' -and (Test-Path -LiteralPath $empty)) $true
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
    } finally {
        Remove-Item -LiteralPath $work -Recurse -Force -ErrorAction SilentlyContinue
    }
}
if ($failed) { Write-Host "$failed failed"; exit 1 }
Write-Host 'install checks ok'
