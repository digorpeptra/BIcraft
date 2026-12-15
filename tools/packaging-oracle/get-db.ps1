# Opens one database connector of Desktop's Get data the way a user does and fills its dialog:
# the ribbon's Get data menu and its More... (page DOM through the DevTools port), the source
# picked in the Get Data dialog by its shown name, its fields filled by number (ie-dom.ps1 -Inputs
# lists them), radio options picked by their text, then OK. Prints the windows Desktop shows next
# (credentials, Navigator or an error). Only loopback servers we run are ever typed in
# (docs/formats/desktop-connectors.md).
# usage: get-db.ps1 -ProcId 1234 -Port 9365 -Source "Amazon Redshift" -Fields "0=127.0.0.1:18001","2=shop"
#        [-Radios "DirectQuery"] [-Gallery "Obtenir les donn"] [-Ok OK]
# The file stays ASCII (Windows PowerShell reads a script without a BOM in the ANSI code page):
# window titles are matched as substrings.
param([int]$ProcId, [int]$Port, [string]$Source, [string[]]$Fields = @(), [string[]]$Radios = @(),
  [string]$Gallery = 'Obtenir les donn', [string]$Ok = 'OK')
$here = $PSScriptRoot
$open = "(() => { const g = document.getElementById('getDataSplitButton'); const b = g && g.querySelectorAll('button')[1]; if (!b) return 'no menu'; b.click(); return 'ok'; })()"
$more = "(() => { const m = [...document.querySelectorAll('[role=menuitem]')].find(b => /^(Plus|More)\.\.\./.test((b.textContent || '').trim())); if (!m) return 'no item'; m.click(); return 'ok'; })()"
node (Join-Path $here 'cdp.mjs') $Port $open
Start-Sleep 2
node (Join-Path $here 'cdp.mjs') $Port $more
for ($i = 0; $i -lt 10; $i++) { Start-Sleep 2; if ((& (Join-Path $here 'windows.ps1') -ProcId $ProcId) -match [regex]::Escape($Gallery)) { break } }
& (Join-Path $here 'ie-dom.ps1') -ProcId $ProcId -Window $Gallery -ClickText $Source
Start-Sleep 1
& (Join-Path $here 'ie-dom.ps1') -ProcId $ProcId -Window $Gallery -Click 'Se connecter'
for ($i = 0; $i -lt 10; $i++) { Start-Sleep 2; if ((& (Join-Path $here 'windows.ps1') -ProcId $ProcId) -match [regex]::Escape($Source)) { break } }
Start-Sleep 2
foreach ($f in $Fields) {
  $n, $v = $f -split '=', 2
  & (Join-Path $here 'ie-dom.ps1') -ProcId $ProcId -Window $Source -Set ([int]$n) -Value $v
}
foreach ($r in $Radios) { & (Join-Path $here 'ie-dom.ps1') -ProcId $ProcId -Window $Source -Radio $r }
& (Join-Path $here 'ie-dom.ps1') -ProcId $ProcId -Window $Source -Click $Ok
Start-Sleep 8
& (Join-Path $here 'windows.ps1') -ProcId $ProcId
