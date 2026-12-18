# Loads every table of the model open in one Desktop instance again from its query (a TMSL
# `refresh` of type `full` on the engine's database), through the public ADOMD.NET client, so the
# engine builds the columns, their dictionaries and sort orders itself instead of reading the
# ones the file holds. Changes only the open model's data; the file is not saved.
# usage: refresh.ps1 -Port 51234 [-Amo DIR]
# -Amo DIR: the folder of the public ADOMD.NET client library, as replay.ps1.
param([int]$Port, [string]$Amo = $(if ($env:BICRAFT_AMO_DIR) { $env:BICRAFT_AMO_DIR } else { 'C:\Program Files\DAX Studio\bin' }))
$ErrorActionPreference = 'Stop'
try { Add-Type -Path (Join-Path $Amo 'Microsoft.AnalysisServices.AdomdClient.dll') } catch { }
$conn = New-Object Microsoft.AnalysisServices.AdomdClient.AdomdConnection("Data Source=localhost:$Port")
$conn.Open()
try {
    $cmd = $conn.CreateCommand(); $cmd.CommandText = 'SELECT [CATALOG_NAME] FROM $SYSTEM.DBSCHEMA_CATALOGS'
    $r = $cmd.ExecuteReader(); $db = $null
    try { if ($r.Read()) { $db = [string]$r.GetValue(0) } } finally { $r.Close() }
    if (-not $db) { 'no database'; exit 1 }
    $tmsl = @{ refresh = @{ type = 'full'; objects = @(@{ database = $db }) } } | ConvertTo-Json -Depth 5 -Compress
    $cmd = $conn.CreateCommand(); $cmd.CommandText = $tmsl
    [void]$cmd.ExecuteNonQuery()
    'refreshed'
} finally { $conn.Close() }
