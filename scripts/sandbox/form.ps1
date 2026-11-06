# Test window inside the sandbox: one big button at a fixed place; each click is written to the mailbox.
Add-Type -AssemblyName System.Windows.Forms, System.Drawing
Add-Type 'using System.Runtime.InteropServices; public static class D { [DllImport("user32.dll")] public static extern bool SetProcessDPIAware(); }'
[D]::SetProcessDPIAware() | Out-Null
$n = 0
$f = New-Object System.Windows.Forms.Form
$f.Text = "sb-form"; $f.StartPosition = "Manual"; $f.Location = New-Object System.Drawing.Point(100, 100)
$f.Size = New-Object System.Drawing.Size(500, 300); $f.TopMost = $true
$b = New-Object System.Windows.Forms.Button
$b.Text = "click 0"; $b.Font = New-Object System.Drawing.Font("Segoe UI", 20)
$b.Location = New-Object System.Drawing.Point(50, 50); $b.Size = New-Object System.Drawing.Size(380, 140)
$b.Add_Click({ $script:n++; $b.Text = "click $script:n"; @{ clicks = $script:n; at = (Get-Date).ToString("o") } | ConvertTo-Json | Out-File -Encoding utf8 C:\agent\mailbox\form-state.json })
$f.Controls.Add($b)
$f.Add_Shown({ @{ clicks = 0; shown = (Get-Date).ToString("o") } | ConvertTo-Json | Out-File -Encoding utf8 C:\agent\mailbox\form-state.json })
[void]$f.ShowDialog()
