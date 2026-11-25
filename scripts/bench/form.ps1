param([string]$Title = 'dd-bench', [string]$State, [switch]$Minimized, [switch]$Second)
# A test window for scripts/bench/baseline.py. Every change is written to $State as JSON, so the benchmark can check
# what really happened without asking doppeldesk.
Add-Type -AssemblyName System.Windows.Forms
$s = @{ text = ''; clicks = 0; picked = ''; saved = ''; changes = 0; line = ''; lineChanges = 0; rich = ''; richChanges = 0; offClicks = 0; limit = 'keep'; offText = 'same'; innerClicks = 0; upper = 'abc'; combo = ''; dark = $false; lineFocus = 0; vanished = $false }
function Save-State { [IO.File]::WriteAllText($State, ($s | ConvertTo-Json -Compress), (New-Object Text.UTF8Encoding $false)) }
$f = New-Object Windows.Forms.Form; $f.Text = $Title; $f.Width = 1250; $f.Height = 608
$f.StartPosition = 'Manual'; $f.Location = New-Object Drawing.Point(60, 50)
if ($Minimized) { $f.WindowState = 'Minimized' }

$strip = New-Object Windows.Forms.ToolStrip
$split = New-Object Windows.Forms.ToolStripSplitButton; $split.Text = 'Borders'; $split.Name = 'bordersSplit'
$split.Add_ButtonClick({ $s.picked = 'default'; Save-State })
foreach ($n in 'Thick box', 'Bottom only', 'No border') {
  $it = New-Object Windows.Forms.ToolStripMenuItem; $it.Text = $n
  $it.Add_Click({ param($o) $s.picked = $o.Text; Save-State }.GetNewClosure())
  [void]$split.DropDownItems.Add($it)
}
[void]$strip.Items.Add($split)

$t = New-Object Windows.Forms.TextBox; $t.Name = 'bodyText'; $t.Multiline = $true; $t.AcceptsReturn = $true
$t.ScrollBars = 'Vertical'; $t.Dock = 'Fill'; $t.Font = New-Object Drawing.Font('Malgun Gothic', 12)
$t.Add_TextChanged({ $s.text = $t.Text; $s.changes++; Save-State })

$panel = New-Object Windows.Forms.FlowLayoutPanel; $panel.Dock = 'Bottom'; $panel.Height = 96
$go = New-Object Windows.Forms.Button; $go.Text = 'Go'; $go.Name = 'goButton'; $go.Width = 120; $go.Height = 36
$go.Add_Click({ $s.clicks++; Save-State })
$sa = New-Object Windows.Forms.Button; $sa.Text = 'Save as...'; $sa.Name = 'saveAsButton'; $sa.Width = 120; $sa.Height = 36
$sa.Add_Click({
  $d = New-Object Windows.Forms.SaveFileDialog; $d.Filter = 'Text (*.txt)|*.txt'; $d.Title = 'dd bench save'
  $d.FileName = 'draft.txt'
  if ($d.ShowDialog($f) -eq 'OK') { [IO.File]::WriteAllText($d.FileName, $t.Text); $s.saved = $d.FileName } else { $s.saved = 'cancelled' }
  Save-State
})
$ln = New-Object Windows.Forms.TextBox; $ln.Name = 'lineText'; $ln.Width = 220  # single-line: sends its own EN_CHANGE
$ln.Add_TextChanged({ $s.line = $ln.Text; $s.lineChanges++; Save-State })
$ln.Add_GotFocus({ $s.focus = 'lineText'; $s.lineFocus++; Save-State })
$rt = New-Object Windows.Forms.RichTextBox; $rt.Name = 'richText'; $rt.Width = 220; $rt.Height = 36  # sends its own EN_CHANGE
$rt.Add_TextChanged({ $s.rich = $rt.Text; $s.richChanges++; Save-State })
$off = New-Object Windows.Forms.Button; $off.Text = 'Off'; $off.Name = 'offButton'; $off.Width = 80; $off.Height = 36
$off.Enabled = $false; $off.Add_Click({ $s.offClicks++; Save-State })  # greyed out: a click must do nothing
# A multi-line box that takes 4 characters, and a greyed-out box: set_value must refuse both and keep their text.
$lim = New-Object Windows.Forms.TextBox; $lim.Name = 'limitText'; $lim.Multiline = $true; $lim.MaxLength = 4
$lim.Width = 120; $lim.Height = 36; $lim.Text = 'keep'; $lim.Add_TextChanged({ $s.limit = $lim.Text; Save-State })
$ot = New-Object Windows.Forms.TextBox; $ot.Name = 'offText'; $ot.Width = 120; $ot.Text = 'same'; $ot.Enabled = $false
$ot.Add_TextChanged({ $s.offText = $ot.Text; Save-State })
# A disabled panel with a button that is itself enabled: Windows gives it no input, so neither may a click.
$pn = New-Object Windows.Forms.Panel; $pn.Name = 'offPanel'; $pn.Width = 100; $pn.Height = 40
$inner = New-Object Windows.Forms.Button; $inner.Text = 'Inner'; $inner.Name = 'innerButton'; $inner.Width = 90; $inner.Height = 34
$inner.Add_Click({ $s.innerClicks++; Save-State }); $pn.Controls.Add($inner); $pn.Enabled = $false
# A box that turns what it gets into capitals: set_value must report what it holds, not claim the value given.
$up = New-Object Windows.Forms.TextBox; $up.Name = 'upperText'; $up.Width = 80; $up.Text = 'abc'; $up.CharacterCasing = 'Upper'
$up.Add_TextChanged({ $s.upper = $up.Text; Save-State })
# A WinForms combo box (class WindowsForms10.COMBOBOX...): set_value must reach its own edit.
$cb = New-Object Windows.Forms.ComboBox; $cb.Name = 'comboText'; $cb.Width = 100; [void]$cb.Items.AddRange(@('one', 'two'))
$cb.Add_TextChanged({ $s.combo = $cb.Text; Save-State })
# For the effect tasks: a checkbox (its own state can be read back) and plain text (a click there does nothing).
$chk = New-Object Windows.Forms.CheckBox; $chk.Text = 'Dark mode'; $chk.Name = 'darkMode'; $chk.Width = 100
$chk.Add_CheckedChanged({ $s.dark = $chk.Checked; Save-State })
$lbl = New-Object Windows.Forms.Label; $lbl.Text = 'Just text'; $lbl.Name = 'plainLabel'; $lbl.Width = 80
# A button that hides itself when clicked (T24: a control that goes away; its old ref must be refused).
$van = New-Object Windows.Forms.Button; $van.Text = 'Vanish'; $van.Name = 'vanishButton'; $van.Width = 80; $van.Height = 36
$van.Add_Click({ $van.Visible = $false; $s.vanished = $true; Save-State })
$panel.Controls.AddRange(@($go, $sa, $ln, $rt, $off, $lim, $ot, $pn, $up, $cb, $chk, $lbl, $van))
$f.Controls.Add($t); $f.Controls.Add($panel); $f.Controls.Add($strip)
if ($Second) {  # a second window of the same program, not owned by the first (T17: whose menu is it?)
  # Its Close is greyed out in the window menu, as some apps do while busy: the window tool must not close it.
  Add-Type -Namespace DdBench -Name SysMenu -MemberDefinition @'
[DllImport("user32.dll")] public static extern IntPtr GetSystemMenu(IntPtr h, bool revert);
[DllImport("user32.dll")] public static extern int EnableMenuItem(IntPtr m, uint id, uint flags);
'@
  $f.Add_Shown({ $f2 = New-Object Windows.Forms.Form; $f2.Text = 'second window'; $f2.StartPosition = 'Manual'
    $f2.Location = New-Object Drawing.Point(950, 80); $f2.Width = 400; $f2.Height = 300; $f2.Show()
    [void][DdBench.SysMenu]::EnableMenuItem([DdBench.SysMenu]::GetSystemMenu($f2.Handle, $false), 0xF060, 0x1) })
}
# The window's DPI awareness as Windows sees it (0 unaware, 1 system, 2 per monitor), for the DPI tasks.
Add-Type -Namespace DdBench -Name Aw -MemberDefinition @'
[DllImport("user32.dll")] public static extern IntPtr GetWindowDpiAwarenessContext(IntPtr h);
[DllImport("user32.dll")] public static extern int GetAwarenessFromDpiAwarenessContext(IntPtr c);
[DllImport("user32.dll")] public static extern uint GetDpiForWindow(IntPtr h);
'@
Add-Type -Namespace DdBench -Name En -MemberDefinition @'
[DllImport("user32.dll")] public static extern bool EnableWindow(IntPtr h, bool on);
[DllImport("user32.dll")] public static extern bool IsWindowEnabled(IntPtr h);
'@
$f.Add_Shown({ $s.awareness = [DdBench.Aw]::GetAwarenessFromDpiAwarenessContext([DdBench.Aw]::GetWindowDpiAwarenessContext($f.Handle))
  $s.dpi = [DdBench.Aw]::GetDpiForWindow($f.Handle)
  # WinForms disables the panel's children with it: turn the button itself back on, natively, so it is an enabled
  # window inside a disabled one (T18), and record that it is.
  [void][DdBench.En]::EnableWindow($inner.Handle, $true)
  $s.innerEnabled = [DdBench.En]::IsWindowEnabled($inner.Handle) -and -not [DdBench.En]::IsWindowEnabled($pn.Handle)
  Save-State })
Save-State
[void]$f.ShowDialog()
