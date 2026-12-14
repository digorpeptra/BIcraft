<#
.SYNOPSIS
  Writes the synthetic Access databases that bicraft-access's tests read (G108).

.DESCRIPTION
  Creates, with the Access database engine through COM (DAO 12.0 and the ACE OLE DB provider,
  installed with Microsoft Access), in the output folder:

    items.accdb      ACE (Access 2007 and later format)
    items.mdb        Jet 4 (Access 2000 format)
    encrypted.mdb    Jet 4, encrypted with the engine's database encryption: its first page
                     only (the header, where a reader learns that the file is encrypted)
    password.accdb   ACE with a database password (which encrypts it): its first page only
    items.tsv        the rows the script inserted into table Items, one line per row, as text
    queries.tsv      the rows the engine gives for each saved query BIcraft runs (in items.accdb),
                     a line `# Name<tab>columns` before each query's rows

  Every row is synthetic and computed from its number. Table Items has the column types the
  reader supports (text with and without Unicode compression, memo inline and longer than a
  page, yes/no, byte, integer, long, single, double, currency, date/time, GUID, decimal and an
  autonumber), several data pages, and one deleted row (ID 11). Table Empty has no row, table
  Blobs an OLE object column (40 bytes in its row), table Files (ACE only) an attachment column,
  table Codes five codes with a title. Saved queries: BigItems, CodeTitles (inner join),
  CodesAndItems (left join), LikeItems (LIKE), TopPrices (TOP with ORDER BY DESC), Flags
  (DISTINCT), ByCode (ORDER BY a column with nulls), which BIcraft runs, and CountByFlag (GROUP BY) and DropNothing (DELETE), which it
  refuses.

  Only this script drives the engine; it opens only the files it creates.

.PARAMETER Out
  The folder to write to (created when missing; existing fixture files are replaced).

.EXAMPLE
  powershell -NoProfile -File tools/access-fixtures/make-fixtures.ps1 -Out crates/access/tests/data
#>
param([Parameter(Mandatory = $true)][string]$Out)

$ErrorActionPreference = 'Stop'
$inv = [Globalization.CultureInfo]::InvariantCulture
New-Item -ItemType Directory -Force $Out | Out-Null
$Out = (Resolve-Path $Out).Path

# DAO constants
$dbLangGeneral = ';LANGID=0x0409;CP=1252;COUNTRY=0'
$dbVersion40 = 64
$dbVersion120 = 128
$dbEncrypt = 2
$dbAttachment = 101
$dbText = 10

function New-Row([int]$i) {
    $label = 'Item {0:000} alpha beta gamma' -f $i
    if ($i -eq 3) { $label = [regex]::Unescape('\u0395\u03bb\u03bb\u03b7\u03bd\u03b9\u03ba\u03ac \u03ba\u03b5\u03af\u03bc\u03b5\u03bd\u03bf 3') }
    if ($i -eq 4) { $label = [regex]::Unescape('Mixed \u00e9t\u00e9 \u03a9mega end') }
    $code = if ($i % 7 -eq 0) { $null } else { 'C{0}' -f $i }
    $notes = $null
    if ($i -eq 1) { $notes = 'Short note' }
    if ($i -eq 2) {
        $sb = New-Object Text.StringBuilder
        $k = 0
        while ($sb.Length -lt 9000) { [void]$sb.Append(('Line {0}: the quick brown fox; ' -f $k)); $k++ }
        $notes = $sb.ToString()
    }
    if ($i -eq 5) { $notes = ('memo five ' * 30).TrimEnd() }
    if ($i -eq 7) { $notes = ([regex]::Unescape('\u03b1\u03b2\u03b3\u03b4\u03b5 \u03b6\u03b7\u03b8 ') * 300).TrimEnd() }
    $stamp = [datetime]::new(2020, 1, 1).AddDays($i).AddMinutes($i)
    if ($i -eq 8) { $stamp = [datetime]::new(1850, 6, 15, 12, 0, 0) }
    $measure = $i * 1.5 - 0.125
    if ($i % 10 -eq 0) { $measure = $null; $stamp = $null }
    $amount = [decimal]$i * [decimal]1.001
    if ($i % 2 -eq 1) { $amount = - $amount }
    if ($i -eq 9) { $amount = [decimal]::Parse('-123456789.123', $inv) }
    [ordered]@{
        Label   = $label
        Code    = $code
        Notes   = $notes
        Active  = ($i % 2 -eq 0)
        Tiny    = [byte]($i % 256)
        Small   = [int16](($i * 37) % 30000 - 15000)
        Big     = [int32]($i * 100000 - 7)
        Ratio   = [single]($i * 0.25)
        Measure = $measure
        Price   = [decimal]$i * [decimal]::Parse('1.2345', $inv)
        Stamp   = $stamp
        Key     = '{' + ('{0:X8}-0000-4000-8000-{1:X12}' -f ($i * 2654435761 % 4294967296), $i) + '}'
        Amount  = $amount
    }
}

function Format-Cell($v) {
    if ($null -eq $v -or $v -is [DBNull]) { return '\N' }
    if ($v -is [bool]) { if ($v) { return 'true' } else { return 'false' } }
    if ($v -is [decimal]) { return $v.ToString('0.############', $inv) }
    if ($v -is [datetime]) { return $v.ToString('yyyy-MM-ddTHH:mm:ss', $inv) }
    if ($v -is [double] -or $v -is [single]) { return ([double]$v).ToString('R', $inv) }
    return ([string]::Format($inv, '{0}', $v))
}

# Sets a field through IDispatch: PowerShell's own binder keeps the value type of an earlier call
function Set-Field($rs, [string]$name, $value) {
    $f = $rs.Fields.Item($name)
    # one argument, built by hand: @() would unroll a byte array
    $arguments = New-Object object[] 1
    $arguments[0] = $value
    [void]$f.GetType().InvokeMember('Value', [Reflection.BindingFlags]::SetProperty, $null, $f, $arguments)
}

function Release($o) {
    if ($null -ne $o) { [void][Runtime.InteropServices.Marshal]::ReleaseComObject($o) }
}

function New-Fixture([string]$name, [int]$version, [string]$locale, [int]$options, [string]$password) {
    $path = Join-Path $Out $name
    if (Test-Path $path) { Remove-Item -Force $path }
    $engine = New-Object -ComObject DAO.DBEngine.120
    $db = $engine.CreateDatabase($path, $locale, $version + $options)
    $db.Close(); Release $db

    # the column types through ANSI-92 DDL (decimal, compression), with the OLE DB provider
    $conn = New-Object -ComObject ADODB.Connection
    $cs = "Provider=Microsoft.ACE.OLEDB.12.0;Data Source=$path"
    if ($password) { $cs += ";Jet OLEDB:Database Password=$password" }
    $conn.Open($cs)
    [void]$conn.Execute(
        'CREATE TABLE Items (ID AUTOINCREMENT PRIMARY KEY, Label TEXT(60) WITH COMPRESSION, ' +
        'Code TEXT(10), Notes MEMO WITH COMPRESSION, Active YESNO, Tiny BYTE, Small SMALLINT, ' +
        'Big INTEGER, Ratio REAL, Measure FLOAT, Price MONEY, Stamp DATETIME, ' +
        '[Key] UNIQUEIDENTIFIER, Amount DECIMAL(12,3))')
    [void]$conn.Execute('CREATE TABLE Empty (Word TEXT(20))')
    [void]$conn.Execute('CREATE TABLE Blobs (ID INTEGER, Picture LONGBINARY)')
    $conn.Close(); Release $conn

    if ($password) { $db = $engine.OpenDatabase($path, $false, $false, ";PWD=$password") }
    else { $db = $engine.OpenDatabase($path) }
    if ($version -eq $dbVersion120) {
        $td = $db.CreateTableDef('Files')
        $td.Fields.Append($td.CreateField('Title', $dbText, 30))
        $td.Fields.Append($td.CreateField('Attached', $dbAttachment))
        $db.TableDefs.Append($td)
        $rs = $db.OpenRecordset('Files')
        $rs.AddNew(); Set-Field $rs 'Title' 'no file'; $rs.Update()
        $rs.Close(); Release $rs; Release $td
    }
    $rs = $db.OpenRecordset('Items')
    $lines = New-Object Collections.Generic.List[string]
    $lines.Add('ID' + "`t" + ((New-Row 1).Keys -join "`t"))
    for ($i = 1; $i -le 300; $i++) {
        $row = New-Row $i
        $rs.AddNew()
        foreach ($k in $row.Keys) {
            $v = $row[$k]
            # DAO takes a yes/no value as -1 or 0
            if ($v -is [bool]) { $v = if ($v) { -1 } else { 0 } }
            if ($null -ne $v) { Set-Field $rs ([string]$k) $v }
        }
        $rs.Update()
        if ($i -ne 11) {
            $cells = @("$i") + @($row.Values | ForEach-Object { Format-Cell $_ })
            $lines.Add($cells -join "`t")
        }
    }
    $rs.Close(); Release $rs
    $db.Execute('DELETE FROM Items WHERE ID = 11')
    $rs = $db.OpenRecordset('Blobs')
    $rs.AddNew(); Set-Field $rs 'ID' 1; Set-Field $rs 'Picture' ([byte[]](1..40)); $rs.Update()
    $rs.Close(); Release $rs
    # table Codes: a few of Items' codes with a title, and one code no item has
    $td = $db.CreateTableDef('Codes')
    $td.Fields.Append($td.CreateField('Code', $dbText, 10))
    $td.Fields.Append($td.CreateField('Title', $dbText, 30))
    $db.TableDefs.Append($td)
    Release $td
    $rs = $db.OpenRecordset('Codes')
    foreach ($c in 'C1', 'C2', 'C5', 'C12', 'C999') {
        $rs.AddNew(); Set-Field $rs 'Code' $c; Set-Field $rs 'Title' ('Title of ' + $c); $rs.Update()
    }
    $rs.Close(); Release $rs
    # saved queries: the simple ones BIcraft runs, then two it refuses
    $queries = [ordered]@{
        BigItems      = 'SELECT ID, Label FROM Items WHERE Big > 1000000;'
        CodeTitles    = 'SELECT i.ID, c.Title AS CodeTitle FROM Items AS i INNER JOIN Codes AS c ON i.Code = c.Code ORDER BY i.ID;'
        CodesAndItems = 'SELECT Codes.Code, Items.Label FROM Codes LEFT JOIN Items ON Codes.Code = Items.Code ORDER BY Codes.Code DESC;'
        LikeItems     = "SELECT ID, Label AS Name FROM Items WHERE (Label LIKE 'Item 1[0-2]5*' OR Label LIKE '*mega*') AND NOT Code IS NULL;"
        TopPrices     = 'SELECT TOP 3 ID, Price AS Cost FROM Items WHERE Active = True AND Stamp IS NOT NULL ORDER BY Price DESC;'
        Flags         = 'SELECT DISTINCT Active FROM Items ORDER BY Active;'
        ByCode        = 'SELECT ID, Code FROM Items WHERE ID <= 30 ORDER BY Code, ID DESC;'
        CountByFlag   = 'SELECT Active, Count(*) AS N FROM Items GROUP BY Active;'
        DropNothing   = 'DELETE FROM Items WHERE ID < 0;'
    }
    foreach ($name in $queries.Keys) {
        $q = $db.CreateQueryDef($name, $queries[$name])
        Release $q
    }
    # the rows the engine itself gives for each query BIcraft runs, in its order
    $answers = New-Object Collections.Generic.List[string]
    foreach ($name in $queries.Keys) {
        if ($name -in 'CountByFlag', 'DropNothing') { continue }
        $rs = $db.OpenRecordset($name)
        $cols = @(for ($c = 0; $c -lt $rs.Fields.Count; $c++) { $rs.Fields.Item($c).Name })
        $answers.Add('# ' + $name + "`t" + ($cols -join "`t"))
        while (-not $rs.EOF) {
            $cells = @(for ($c = 0; $c -lt $rs.Fields.Count; $c++) { Format-Cell $rs.Fields.Item($c).Value })
            $answers.Add($cells -join "`t")
            $rs.MoveNext()
        }
        $rs.Close(); Release $rs
    }
    $db.Close(); Release $db
    Release $engine
    [GC]::Collect(); [GC]::WaitForPendingFinalizers()
    return @($lines, $answers)
}

$lines, $answers = New-Fixture 'items.accdb' $dbVersion120 $dbLangGeneral 0 $null
$utf8 = New-Object Text.UTF8Encoding $false
[IO.File]::WriteAllText((Join-Path $Out 'items.tsv'), (($lines -join "`n") + "`n"), $utf8)
[IO.File]::WriteAllText((Join-Path $Out 'queries.tsv'), (($answers -join "`n") + "`n"), $utf8)
[void](New-Fixture 'items.mdb' $dbVersion40 $dbLangGeneral 0 $null)
[void](New-Fixture 'encrypted.mdb' $dbVersion40 $dbLangGeneral $dbEncrypt $null)
[void](New-Fixture 'password.accdb' $dbVersion120 ($dbLangGeneral + ';pwd=fixture') 0 'fixture')
# the encrypted files keep their header page only (4096 bytes), to keep the fixtures small
foreach ($name in 'encrypted.mdb', 'password.accdb') {
    $path = Join-Path $Out $name
    $head = New-Object byte[] 4096
    $stream = [IO.File]::OpenRead($path)
    [void]$stream.Read($head, 0, 4096)
    $stream.Close()
    [IO.File]::WriteAllBytes($path, $head)
}
Get-ChildItem $Out | Select-Object Name, Length
