# Loads one CSV file into the report open in a Desktop process the way a user does: Home ›
# Get data's menu › Text/CSV (page DOM through the DevTools port), the Open dialog filled by
# window messages (save-as.ps1), then the preview dialog's Load button (ie-dom.ps1).
# usage: get-csv.ps1 -ProcId 1234 -Port 9351 -Path C:\work\Sales.csv [-Button Charger]
param([int]$ProcId, [int]$Port, [string]$Path, [string]$Button = 'Charger')
$here = $PSScriptRoot
$open = "(() => { const g = document.getElementById('getDataSplitButton'); const b = g && g.querySelectorAll('button')[1]; if (!b) return 'no menu'; b.click(); return 'ok'; })()"
node (Join-Path $here 'cdp.mjs') $Port $open
Start-Sleep 2
$pick = "(() => { const m = [...document.querySelectorAll('[role=menuitem]')].find(b => (b.textContent||'').trim().startsWith('Texte/CSV') || (b.textContent||'').trim().startsWith('Text/CSV')); if (!m) return 'no item'; m.click(); return 'ok'; })()"
node (Join-Path $here 'cdp.mjs') $Port $pick
Start-Sleep 5
& (Join-Path $here 'save-as.ps1') -ProcId $ProcId -Path $Path | Select-Object -Last 1
$leaf = [IO.Path]::GetFileName($Path)
for ($i = 0; $i -lt 12; $i++) {
  Start-Sleep 5
  $r = & (Join-Path $here 'ie-dom.ps1') -ProcId $ProcId -Window $leaf -Click $Button
  if ($r -like 'clicked*') { $r; break }
}
