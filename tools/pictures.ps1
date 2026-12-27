# Starts Orbit with sample data and saves pictures of its windows. Used by the Windows workflow.
param([string]$Exe, [string]$Out)
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Windows.Forms, System.Drawing
New-Item -ItemType Directory -Force $Out | Out-Null
$data = Join-Path ([IO.Path]::GetTempPath()) 'orbit-pictures'
Remove-Item -Recurse -Force $data -ErrorAction SilentlyContinue
$docs = Join-Path $data 'Documents'
New-Item -ItemType Directory -Force $docs | Out-Null
'Budget.xlsx', 'Launch plan.docx', 'Meeting notes.txt' | ForEach-Object { Set-Content (Join-Path $docs $_) 'sample' }
@{ folders = @($docs); browser_bookmarks = $false; recent_files = $false } | ConvertTo-Json | Set-Content -Encoding ascii (Join-Path $data 'settings.json')
$env:ORBIT_DATA_DIR = $data

function Save-Screen($name) {
    $b = [System.Windows.Forms.Screen]::PrimaryScreen.Bounds
    $bmp = New-Object System.Drawing.Bitmap $b.Width, $b.Height
    $g = [System.Drawing.Graphics]::FromImage($bmp)
    $g.CopyFromScreen($b.Location, [System.Drawing.Point]::Empty, $b.Size)
    $bmp.Save((Join-Path (Resolve-Path $Out) "$name.png"))
}

Start-Process notepad (Join-Path $docs 'Meeting notes.txt')
Start-Process explorer $docs
Start-Sleep 6
Start-Process $Exe '--background'
Start-Sleep 5
Start-Process $Exe '--save Writing'
Start-Sleep 3
Start-Process $Exe
Start-Sleep 3
Save-Screen 'palette'
[System.Windows.Forms.SendKeys]::SendWait('note')
Start-Sleep 1
Save-Screen 'search'
[System.Windows.Forms.SendKeys]::SendWait('{ESC}{ESC}')
Start-Process $Exe '--settings'
Start-Sleep 3
Save-Screen 'settings'
Start-Process $Exe '--quit'
