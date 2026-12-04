"""A Save As dialog (the Windows common file dialog) on the hidden desktop, through MCP:
1. a click by ref on the button that opens it returns at once, and ui_tree can read the dialog afterwards
   (UI Automation's Invoke used to wait until the dialog closed and block every UI Automation call meanwhile);
2. a path typed with a trailing newline saves (Enter has to reach the dialog's own message loop);
3. set_value on the file name box and a click by ref on Save save too.
4. In a login window of two boxes (WinForms), "user<Tab>password" typed in one type_text puts the password in the
   password box, also when the window checks the first box for 300 ms as it is left, and from a one-line box with
   AcceptsTab; a window that keeps the focus in the first box (its check fails) gets an error and nothing after the
   Tab; a box that takes Tab as text gets it without a wait, also in place of selected text; a window that rewrites
   the first box as it is left still gets the password in the password box; when a box takes the Tab as text and
   its form takes the focus away and gives it on later, the rest goes where it is given. The password is a dummy.
Each save is checked on disk. Run after `cargo build --release`: python scripts/mcp_dialog.py"""
import os, re, sys, time

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from mcp_sandbox import OUT, Client  # noqa: E402
from mcp_tools import wait  # noqa: E402

FORM = r"""Add-Type -AssemblyName System.Windows.Forms
$f = New-Object Windows.Forms.Form; $f.Text = 'dd-save test'; $f.Width = 700; $f.Height = 400
$f.StartPosition = 'Manual'; $f.Location = New-Object Drawing.Point(60, 60)
$t = New-Object Windows.Forms.TextBox; $t.Multiline = $true; $t.Dock = 'Fill'; $t.Text = 'saved through the common dialog'
$f.Controls.Add($t)
$b = New-Object Windows.Forms.Button; $b.Text = 'Save as...'; $b.Dock = 'Bottom'; $b.Height = 40
$b.Add_Click({
  $d = New-Object Windows.Forms.SaveFileDialog; $d.Filter = 'Text (*.txt)|*.txt'; $d.Title = 'dd save dialog'
  if ($d.ShowDialog($f) -eq 'OK') { [IO.File]::WriteAllText($d.FileName, $t.Text); $f.Text = 'saved: ' + $d.FileName }
  else { $f.Text = 'cancelled' }
})
$f.Controls.Add($b)
[void]$f.ShowDialog()"""
LOGIN = r"""Add-Type -AssemblyName System.Windows.Forms
$f = New-Object Windows.Forms.Form; $f.Text = '%(title)s'; $f.Width = 420; $f.Height = 220
$f.StartPosition = 'Manual'; $f.Location = New-Object Drawing.Point(80, 80)
$u = New-Object Windows.Forms.TextBox; $u.Left = 20; $u.Top = 20; $u.Width = 300; $u.TabIndex = 0
$p = New-Object Windows.Forms.TextBox; $p.Left = 20; $p.Top = 60; $p.Width = 300; $p.TabIndex = 1; $p.UseSystemPasswordChar = $true
$f.Controls.Add($u); $f.Controls.Add($p)
%(extra)s
$f.Add_FormClosing({ [IO.File]::WriteAllText('%(out)s', 'user=[' + $u.Text + '] pass=[' + $p.Text + ']') })
$f.Add_Shown({ [void]$u.Focus() })
[void]$f.ShowDialog()"""
results = []


def check(name, ok, detail=""):
    results.append(bool(ok))
    print("%-4s %s %s" % ("ok" if ok else "FAIL", name, detail), flush=True)
    return ok


def text(r):
    return r["content"][0]["text"]


c = Client("dialog-test")
paths = [os.path.join(OUT, "dd-dialog-%d.txt" % i) for i in (1, 2)]
for p in paths:
    if os.path.exists(p):
        os.remove(p)
try:
    c.call("session_start", backend="hidden")
    c.call("launch", command="powershell.exe", args=["-NoProfile", "-WindowStyle", "Hidden", "-Command", FORM])
    r, _ = c.call("wait_for", control="Save as", window="dd-save test", timeout_ms=30000)
    ref = re.search(r"(@\d+\.\d+) Button", text(r)).group(1)

    t0 = time.time()
    r, _ = c.call("click", ref=ref)
    ms = (time.time() - t0) * 1000
    check("a click by ref on a button that opens a modal dialog returns at once", ms < 1000, "%.0f ms: %s" % (ms, text(r)[:60]))
    c.call("wait_for", title="dd save dialog", timeout_ms=10000)
    r, _ = c.call("ui_tree", window="dd save dialog", find="저장")
    save = re.search(r'(@\d+\.\d+) Button "저장', text(r)) or re.search(r'(@\d+\.\d+) Button "Save', text(r))
    check("ui_tree reads the dialog while it is open", not r.get("isError") and save, text(r).strip()[:100])

    c.call("type_text", text=paths[0] + "\n")
    got = wait(lambda: os.path.exists(paths[0]) and open(paths[0]).read() or None, 8)
    check("a typed path ending in a newline saves through the dialog", got == "saved through the common dialog", repr(got))

    r, _ = c.call("click", ref=ref)  # the main window's button again (the form is back in front)
    c.call("wait_for", title="dd save dialog", timeout_ms=10000)
    r, _ = c.call("ui_tree", window="dd save dialog", find="파일 이름")
    box = re.search(r"(@\d+\.\d+) Edit", text(r)) or re.search(r'(@\d+\.\d+) Edit "File name', text(r))
    r2, _ = c.call("ui_tree", window="dd save dialog", find="저장")
    save = re.search(r'(@\d+\.\d+) Button "저장', text(r2)) or re.search(r'(@\d+\.\d+) Button "Save', text(r2))
    if check("the file name box and Save button are found by ui_tree", box and save):
        c.call("set_value", ref=box.group(1), value=paths[1])
        c.call("click", ref=save.group(1))
        got = wait(lambda: os.path.exists(paths[1]) and open(paths[1]).read() or None, 8)
        check("set_value + a click by ref on Save saves", got == "saved through the common dialog", repr(got))

    def login(name, extra, typed):
        out = os.path.join(OUT, "dd-login-%s.txt" % name)
        paths.append(out)
        if os.path.exists(out):
            os.remove(out)
        title = "dd login " + name
        c.call("launch", command="powershell.exe", args=["-NoProfile", "-WindowStyle", "Hidden", "-Command",
                                                         LOGIN % {"title": title, "extra": extra, "out": out}])
        c.call("wait_for", title=title, timeout_ms=30000)
        time.sleep(0.5)
        t0 = time.time()
        r, _ = c.call("type_text", text=typed)
        ms = (time.time() - t0) * 1000
        c.call("window", window=title, action="close")
        return wait(lambda: os.path.exists(out) and open(out).read() or None, 8), ms, r
    right = "user=[dd-user] pass=[dd-secret-123]"
    got, ms, _ = login("plain", "", "dd-user\tdd-secret-123")
    check("user<Tab>password in a login window: the password goes in the password box", got == right, "%r, %.0f ms" % (got, ms))
    got, ms, _ = login("late", "$u.Add_Validating({ Start-Sleep -Milliseconds 300 })", "dd-user\tdd-secret-123")
    check("... also when the window checks the first box for 300 ms as it is left", got == right, "%r, %.0f ms" % (got, ms))
    got, ms, _ = login("one-line", "$u.AcceptsTab = $true", "dd-user\tdd-secret-123")
    check("... also from a one-line box with AcceptsTab (it says it takes Tab, and the form moves on)", got == right,
          "%r, %.0f ms" % (got, ms))
    # The check fails once: the form keeps the focus in the user box. Closing the window checks it again.
    held = "$global:held = $true; $u.Add_Validating({ if ($global:held) { $global:held = $false; $_.Cancel = $true } })"
    got, ms, r = login("held", held, "dd-user\tdd-secret-123")
    check("a form that keeps the focus at the Tab: an error, and nothing after the Tab typed",
          got == "user=[dd-user] pass=[]" and r.get("isError") and "stopped at a Tab" in text(r), "%r, %.0f ms" % (got, ms))
    got, ms, _ = login("keeps", "$u.Multiline = $true; $u.AcceptsTab = $true; $u.Height = 30", "a\tb")
    check("a box that takes Tab as text gets it, without the wait for the focus to move",
          got == "user=[a\tb] pass=[]" and ms < 900, "%r, %.0f ms" % (got, ms))
    selected = "$u.Multiline = $true; $u.AcceptsTab = $true; $u.Height = 30; $u.Text = 'abc'; $u.Add_GotFocus({ $u.SelectAll() })"
    got, ms, _ = login("selected", selected, "\tb")
    check("... also when the Tab takes the place of selected text (the box is not one longer)",
          got == "user=[\tb] pass=[]" and ms < 900, "%r, %.0f ms" % (got, ms))
    # A box that says it takes Tab (one line, AcceptsTab) whose form rewrites it as it is left, then moves on.
    rewrite = "$u.AcceptsTab = $true; $u.Add_Validating({ $u.Text = $u.Text.ToUpper(); Start-Sleep -Milliseconds 300 })"
    got, ms, _ = login("rewrite", rewrite, "dd-user\tdd-secret-123")
    check("... also when the window rewrites the first box as it is left", got == "user=[DD-USER] pass=[dd-secret-123]",
          "%r, %.0f ms" % (got, ms))
    # A box that takes the Tab as text, whose form then takes the focus away (SetFocus(NULL)) and gives it to the
    # password box 300 ms later: the rest waits for the focus and goes there, not back into the first box.
    away = ("Add-Type -Name F -Namespace Dd -MemberDefinition '[DllImport(\"user32.dll\")] public static extern IntPtr SetFocus(IntPtr h);'\n"
            "$u.Multiline = $true; $u.AcceptsTab = $true; $u.Height = 30; $global:away = $false\n"
            "$u.Add_TextChanged({ if (-not $global:away -and $u.Text.Contains(\"`t\")) { $global:away = $true\n"
            "  [void][Dd.F]::SetFocus([IntPtr]::Zero); $global:tm = New-Object Windows.Forms.Timer; $global:tm.Interval = 300\n"
            "  $global:tm.Add_Tick({ $global:tm.Stop(); [void]$p.Focus() }); $global:tm.Start() } })")
    got, ms, _ = login("away", away, "a\tb")
    check("... and when the form takes the focus away after the Tab and gives it on later, the rest goes there",
          got == "user=[a\t] pass=[b]", "%r, %.0f ms" % (got, ms))
finally:
    c.call("session_stop"); c.p.stdin.close(); c.p.wait(10)
for p in paths:
    if os.path.exists(p):
        os.remove(p)
print("mcp dialog", "ok" if results and all(results) else "FAILED")
sys.exit(0 if results and all(results) else 1)
