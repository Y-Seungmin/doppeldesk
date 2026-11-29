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
Remove-Item Env:DOPPEL_TEST_HOME

# The registry: a value with %VARIABLES% stays REG_EXPAND_SZ and unexpanded; a REG_SZ stays REG_SZ.
# A key of its own, made for this run (a key that is there already is not touched).
$key = 'HKCU:\Software\doppeldesk-install-test-' + [Guid]::NewGuid().ToString('N')
if (Test-Path -LiteralPath $key) { throw "$key is there already" }
New-Item -Path $key | Out-Null
try {
    New-ItemProperty -LiteralPath $key -Name Path -Value '%SystemRoot%\system32;C:\x' -PropertyType ExpandString -Force | Out-Null
    Set-UserPath $d $true $key
    $k = Get-Item -LiteralPath $key
    Check 'registry: added, still REG_EXPAND_SZ' ([string]$k.GetValueKind('Path')) 'ExpandString'
    Check 'registry: %VARIABLE% not expanded' ([string]$k.GetValue('Path', '', 'DoNotExpandEnvironmentNames')) "%SystemRoot%\system32;C:\x;$d"
    Set-UserPath $d $false $key
    Check 'registry: removed, the rest as it was' ([string](Get-Item -LiteralPath $key).GetValue('Path', '', 'DoNotExpandEnvironmentNames')) '%SystemRoot%\system32;C:\x'
    New-ItemProperty -LiteralPath $key -Name Path -Value 'C:\x' -PropertyType String -Force | Out-Null
    Set-UserPath $d $true $key
    Check 'registry: a REG_SZ stays REG_SZ' ([string](Get-Item -LiteralPath $key).GetValueKind('Path')) 'String'
    Remove-ItemProperty -LiteralPath $key -Name Path
    Set-UserPath $d $true $key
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
        # A zip without the helper is refused, even with its checksum.
        $part = Join-Path $work 'part'
        Expand-Archive -LiteralPath $zipPath -DestinationPath $part
        Remove-Item -LiteralPath (Get-ChildItem -LiteralPath $part -Recurse -Filter 'doppel-guest.exe').FullName
        $partZip = Join-Path $work 'part.zip'
        Compress-Archive -Path (Join-Path $part '*') -DestinationPath $partZip
        Set-Content -LiteralPath "$partZip.sha256" ((Get-FileHash -LiteralPath $partZip).Hash.ToLowerInvariant() + '  part.zip')
        $out = & $run @('-Zip', $partZip, '-Dir', (Join-Path $work 'no'), '-NoPath')
        Check 'a zip without doppel-guest.exe is not installed' ($out -match 'no doppel-guest.exe' -and -not (Test-Path (Join-Path $work 'no'))) $true
        # What the install did not put there stays, through an install and the uninstall.
        Set-Content -LiteralPath (Join-Path $to 'notes.old.txt') 'mine'
        $out = & $run @('-Zip', $zipPath, '-Dir', $to, '-NoPath')
        Check 'a file of the person''s in the folder outlives an install' (Test-Path (Join-Path $to 'notes.old.txt')) $true
        Start-Sleep -Milliseconds 500
        $out = & $run @('-Uninstall', '-Dir', $to, '-NoPath')
        Check 'uninstall removes what was installed and leaves the rest' ((-not (Test-Path (Join-Path $to 'doppel.exe'))) -and (Test-Path (Join-Path $to 'notes.old.txt')) -and $out -notmatch 'from your PATH') $true
        Remove-Item -LiteralPath (Join-Path $to 'notes.old.txt')
        $out = & $run @('-Zip', $zipPath, '-Dir', $to, '-NoPath')
        $out = & $run @('-Uninstall', '-Dir', $to, '-NoPath')
        Check 'uninstall of a folder with only the install in it removes the folder' (Test-Path $to) $false
        $mine = Join-Path $work 'mine'
        New-Item -ItemType Directory -Path $mine | Out-Null
        Set-Content -LiteralPath (Join-Path $mine 'notes.txt') 'mine'
        $out = & $run @('-Uninstall', '-Dir', $mine, '-NoPath')
        Check 'uninstall of a folder that is not an install refuses' ($out -match 'holds no doppeldesk install' -and (Test-Path (Join-Path $mine 'notes.txt'))) $true
    } finally {
        Remove-Item -LiteralPath $work -Recurse -Force -ErrorAction SilentlyContinue
    }
}
if ($failed) { Write-Host "$failed failed"; exit 1 }
Write-Host 'install checks ok'
