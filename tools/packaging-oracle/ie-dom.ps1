# Reads or clicks the page of one of Desktop's dialogs that host an Internet Explorer_Server
# control (Get data's file preview, the Navigator): the page's document is obtained with the
# WM_HTML_GETOBJECT message, its buttons and visible text listed, and the button whose text or
# title matches clicked. It reads and clicks what the dialog draws (the DOM), never its scripts.
# usage: ie-dom.ps1 -ProcId 1234 -Window "Sales.csv" [-Click "Charger"] [-Text] [-Checkbox CLASS [-Toggle]]
#        [-Radios] [-Radio TEXT] [-ClickText TEXT [-Nth N]] [-Inputs] [-Set N (-Value V | -ValueFile FILE)] [-Checks] [-Tick TEXT]
#        [-Roles [-Pick N [-Html | -Key CODE]]]
param([int]$ProcId, [string]$Window, [string]$Click = '', [switch]$Text, [string]$Checkbox = '', [switch]$Toggle,
  [switch]$Radios, [string]$Radio = '', [string]$ClickText = '', [switch]$Inputs, [int]$Set = -1, [string]$Value = '',
  [string]$ValueFile = '', [switch]$Checks, [string]$Tick = '', [switch]$Roles, [int]$Pick = -1, [switch]$Html, [int]$Key = 0, [int]$Nth = -1)
Add-Type -TypeDefinition @"
using System; using System.Text; using System.Collections.Generic; using System.Runtime.InteropServices;
public class OracleIe {
  public delegate bool EnumProc(IntPtr h, IntPtr l);
  [DllImport("user32.dll")] public static extern bool EnumWindows(EnumProc f, IntPtr l);
  [DllImport("user32.dll")] public static extern bool EnumChildWindows(IntPtr p, EnumProc f, IntPtr l);
  [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr h, out uint pid);
  [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr h);
  [DllImport("user32.dll", CharSet=CharSet.Unicode)] public static extern int GetWindowText(IntPtr h, StringBuilder s, int n);
  [DllImport("user32.dll", CharSet=CharSet.Unicode)] public static extern int GetClassName(IntPtr h, StringBuilder s, int n);
  [DllImport("user32.dll", CharSet=CharSet.Unicode)] public static extern uint RegisterWindowMessage(string s);
  [DllImport("user32.dll")] public static extern bool PostMessage(IntPtr h, uint m, IntPtr w, IntPtr l);
  [DllImport("user32.dll")] public static extern IntPtr SendMessageTimeout(IntPtr h, uint m, IntPtr w, IntPtr l, uint flags, uint timeout, out IntPtr result);
  [DllImport("oleacc.dll", PreserveSig=false)] [return: MarshalAs(UnmanagedType.Interface)]
  public static extern object ObjectFromLresult(IntPtr lResult, [MarshalAs(UnmanagedType.LPStruct)] Guid riid, IntPtr wParam);
  public static List<IntPtr> Servers(uint pid, string title) {
    var all = new List<IntPtr>();
    EnumWindows((h, l) => { uint p; GetWindowThreadProcessId(h, out p); if (p != pid || !IsWindowVisible(h)) return true;
      var t = new StringBuilder(512); GetWindowText(h, t, 512); if (t.ToString().IndexOf(title, StringComparison.OrdinalIgnoreCase) < 0) return true;
      EnumChildWindows(h, (c, l2) => { var s = new StringBuilder(256); GetClassName(c, s, 256); if (s.ToString() == "Internet Explorer_Server") all.Add(c); return true; }, IntPtr.Zero);
      return all.Count == 0; }, IntPtr.Zero);
    return all;
  }
  public static object Document(IntPtr server) {
    uint msg = RegisterWindowMessage("WM_HTML_GETOBJECT"); IntPtr res;
    SendMessageTimeout(server, msg, IntPtr.Zero, IntPtr.Zero, 2, 5000, out res);
    if (res == IntPtr.Zero) return null;
    return ObjectFromLresult(res, new Guid("626FC520-A41E-11CF-A731-00A0C9082637"), IntPtr.Zero);
  }
}
"@
# a dialog may host several pages (the Navigator's list and its preview): the one with the most text
$servers = [OracleIe]::Servers($ProcId, $Window)
if ($servers.Count -eq 0) { 'no such dialog'; exit 1 }
$doc = $null; $most = -1
foreach ($s in $servers) {
  $d = [OracleIe]::Document($s)
  $n = if ($d -and $d.body) { ("" + $d.body.innerText).Length } else { -1 }
  if ($n -gt $most) { $doc = $d; $most = $n; $page = $s }
}
if (-not $doc) { 'no document'; exit 1 }
if ($Text) { $doc.body.innerText }
# -ClickText TEXT: clicks the innermost element whose text is TEXT (a list entry, a tab, a check box
# label: what the dialog draws as plain elements rather than buttons): the last one, or with -Nth N the
# N-th from 0 when several have that text (the Options dialog lists Report settings twice)
if ($ClickText) {
  $hit = $null; $seen = 0
  foreach ($e in $doc.all) { if ((("" + $e.innerText).Trim()) -eq $ClickText) { if ($Nth -lt 0 -or $seen -eq $Nth) { $hit = $e }; $seen++ } }
  if (-not $hit) { "no element '$ClickText'"; exit 1 }
  $hit.click(); "clicked text '$ClickText' ($($hit.tagName))"; exit 0
}
# -Checks: each check box (a checkbox input or role=checkbox) with its text, state and visibility;
# -Tick TEXT clicks the shown one whose text is TEXT (a Navigator item's check box)
if ($Checks -or $Tick) {
  foreach ($e in $doc.all) {
    $role = try { "" + $e.getAttribute('role') } catch { '' }
    if (-not ((("" + $e.tagName) -eq 'INPUT' -and $e.type -eq 'checkbox') -or $role -eq 'checkbox')) { continue }
    # the item's own text, else its parent's (a bare input box); a parent holding several items is ambiguous
    $label = ("" + $e.innerText).Trim(); if (-not $label) { $label = ("" + $e.parentElement.innerText).Trim() }
    if ($Tick) { if ($label -eq $Tick -and $e.offsetWidth -gt 0) {
      # the Navigator draws an item's box as a child `o-action-checkbox`: the item itself only selects
      $box = @($e.getElementsByTagName('div')) | Where-Object { ("" + $_.className) -like '*o-action-checkbox*' } | Select-Object -First 1
      if ($box) { $box.click() } else { $e.click() }
      "ticked '$label'"; exit 0
    }; continue }
    "checkbox '$label' checked=$($e.checked) aria-checked=$($e.getAttribute('aria-checked')) visible=$($e.offsetWidth -gt 0)"
  }
  if ($Tick) { "no check box '$Tick'"; exit 1 }
  exit 0
}
# -Roles: each shown element with an ARIA role (combo boxes, tree items, buttons the dialog draws as
# plain elements), numbered, with its tag, role, class and text; -Pick N clicks the Nth of them,
# -Html prints its markup, -Key CODE presses a key on it. A drop-down (role=combobox) opens with
# -Key 40 (down), its list a separate untitled window (-Window '' -ClickText OPTION picks one); a
# Navigator folder (role=treeitem) expands with -Key 39 (right).
if ($Roles) {
  $i = 0
  foreach ($e in $doc.all) {
    $role = try { "" + $e.getAttribute('role') } catch { '' }
    if (-not $role -or $e.offsetWidth -le 0) { continue }
    $t = ("" + $e.innerText).Trim() -replace '\s+', ' '; if ($t.Length -gt 50) { $t = $t.Substring(0, 50) }
    if ($Pick -eq $i -and $Html) { $e.outerHTML; exit 0 }
    # -Key CODE: a key press on the element (40 down, 38 up, 13 enter: a drop-down's keyboard)
    if ($Pick -eq $i -and $Key) {
      $e.focus()
      # the key as the page's window receives one (WM_KEYDOWN, WM_KEYUP): the focused element gets it
      [void][OracleIe]::PostMessage($page, 0x100, [IntPtr]$Key, [IntPtr]1)
      [void][OracleIe]::PostMessage($page, 0x101, [IntPtr]$Key, [IntPtr]0xC0000001L)
      Start-Sleep -Milliseconds 300
      "key $Key on $i [$role]: $(([string]$e.innerText).Trim())"; exit 0
    }
    if ($Pick -eq $i) {
      # the mouse button down and up, then the click (on its arrow when it draws one)
      $arrow = @($e.getElementsByTagName('div')) | Where-Object { ("" + $_.className) -like '*arrow*' } | Select-Object -First 1
      $target = if ($arrow) { $arrow } else { $e }
      foreach ($name in 'mousedown', 'mouseup', 'click') { try { $ev = $doc.createEvent('MouseEvents'); $ev.initMouseEvent($name, $true, $true, $doc.parentWindow, 1, 0, 0, 0, 0, $false, $false, $false, $false, 0, $null); [void]$target.dispatchEvent($ev) } catch { } }
      "clicked $i [$role] '$t'"; exit 0
    }
    if ($Pick -lt 0) { "$i $($e.tagName) role=$role class='$($e.className)' text='$t'" }
    $i++
  }
  exit 0
}
# -Inputs: the visible text inputs, numbered, with their id, type, label and value (passwords hidden);
# -Set N fills the Nth with -Value or with the content of -ValueFile (a password never passes
# through the command line), then raises the input and change events the page listens to
$fields = @(foreach ($e in $doc.all) { $t = "" + $e.tagName; if (($t -eq 'INPUT' -and @('text','password','') -contains ("" + $e.type)) -or $t -eq 'TEXTAREA') { $e } })
if ($Inputs) {
  $i = 0
  foreach ($f in $fields) {
    $label = (("" + $f.getAttribute('aria-label')), ("" + $f.title), ("" + $f.placeholder)) | Where-Object { $_ } | Select-Object -First 1
    $shown = if ($f.type -eq 'password') { "($(('' + $f.value).Length) chars)" } else { "'$($f.value)'" }
    "input $i id=$($f.id) type=$($f.type) label='$label' value=$shown visible=$($f.offsetWidth -gt 0)"; $i++
  }
  exit 0
}
if ($Set -ge 0) {
  $f = $fields[$Set]; if (-not $f) { "no input $Set"; exit 1 }
  $v = if ($ValueFile) { (Get-Content -Raw -LiteralPath $ValueFile).Trim() } else { $Value }
  $f.focus(); $f.value = $v
  foreach ($name in 'input', 'change', 'keyup', 'blur') { try { $ev = $doc.createEvent('HTMLEvents'); $ev.initEvent($name, $true, $true); [void]$f.dispatchEvent($ev) } catch { } }
  "set input $Set"; exit 0
}
# -Checkbox CLASS: the role=checkbox inside the element whose class holds CLASS (the Options
# dialog's `js-isRelationshipAutodetectionEnabledCheck`…): prints aria-checked, and with -Toggle
# clicks it and prints it again
if ($Checkbox) {
  foreach ($e in $doc.all) {
    if (("" + $e.className) -notlike "*$Checkbox*") { continue }
    foreach ($c in $e.getElementsByTagName('div')) {
      if ($(try { "" + $c.getAttribute('role') } catch { '' }) -ne 'checkbox') { continue }
      "aria-checked=$($c.getAttribute('aria-checked'))"
      if ($Toggle) { $c.click(); Start-Sleep 1; "after click aria-checked=$($c.getAttribute('aria-checked'))" }
      exit 0
    }
  }
  "no checkbox '$Checkbox'"; exit 1
}
# -Radios: each radio option (a radio input or role=radio) with its text and whether it is
# checked; -Radio TEXT clicks the one whose text starts with TEXT
if ($Radios -or $Radio) {
  foreach ($e in $doc.all) {
    $role = try { "" + $e.getAttribute('role') } catch { '' }
    if (-not (($("" + $e.tagName) -eq 'INPUT' -and $e.type -eq 'radio') -or $role -eq 'radio')) { continue }
    $label = ("" + $e.parentElement.innerText).Trim()
    if ($Radio -and $label -like "$Radio*") { $e.click(); "clicked radio '$label'"; exit 0 }
    if (-not $Radio) { "radio '$label' checked=$($e.checked) aria-checked=$($e.getAttribute('aria-checked'))" }
  }
  if ($Radio) { "no radio '$Radio'"; exit 1 }
  exit 0
}
# buttons: <button>, button inputs and elements with role=button (the dialogs draw theirs as such)
$buttons = @(foreach ($e in $doc.all) {
  $tag = "" + $e.tagName
  $role = try { "" + $e.getAttribute('role') } catch { '' }
  if ($tag -eq 'BUTTON' -or $role -eq 'button' -or ($tag -eq 'INPUT' -and ($e.type -eq 'button' -or $e.type -eq 'submit'))) { $e }
})
foreach ($b in $buttons) {
  $label = (("" + $b.innerText).Trim(), ("" + $b.value).Trim(), ("" + $b.title).Trim()) | Where-Object { $_ } | Select-Object -First 1
  # a button the dialog keeps hidden (another tab's) has no width: only a shown one is clicked
  if ($Click -and $label -eq $Click -and $b.offsetWidth -gt 0) { $b.click(); "clicked '$label'"; exit 0 }
  if (-not $Click) { "button '$label' disabled=$($b.disabled) visible=$($b.offsetWidth -gt 0)" }
}
if ($Click) { "no button '$Click'"; exit 1 }
