# Fills Windows' Save As dialog (#32770) of a Desktop process through window messages (no
# keyboard, no focus needed): lists the file types, sets the file name, clicks Save. The file is
# saved with the dialog's current type (a new report: .pbix); selecting another type by message
# did not take (2026-12-13), so a PBIX is read instead of a project (its Report/definition is PBIR).
# Open the dialog first: the title bar's Save (UI Automation id `save`), then "Browse this device".
# usage: save-as.ps1 -ProcId 1234 -Path C:\work\New.pbix   |   save-as.ps1 -ProcId 1234 -ListOnly
param([int]$ProcId, [string]$Path = '', [switch]$ListOnly)
Add-Type -TypeDefinition @"
using System; using System.Text; using System.Collections.Generic; using System.Runtime.InteropServices;
public class W32 {
  public delegate bool EnumProc(IntPtr h, IntPtr l);
  [DllImport("user32.dll")] public static extern bool EnumWindows(EnumProc f, IntPtr l);
  [DllImport("user32.dll")] public static extern bool EnumChildWindows(IntPtr p, EnumProc f, IntPtr l);
  [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr h, out uint pid);
  [DllImport("user32.dll", CharSet=CharSet.Unicode)] public static extern int GetClassName(IntPtr h, StringBuilder s, int n);
  [DllImport("user32.dll", CharSet=CharSet.Unicode)] public static extern int GetWindowText(IntPtr h, StringBuilder s, int n);
  [DllImport("user32.dll")] public static extern int GetDlgCtrlID(IntPtr h);
  [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr h);
  [DllImport("user32.dll")] public static extern IntPtr GetParent(IntPtr h);
  [DllImport("user32.dll", CharSet=CharSet.Unicode)] public static extern IntPtr SendMessage(IntPtr h, uint m, IntPtr w, string l);
  [DllImport("user32.dll", CharSet=CharSet.Unicode)] public static extern IntPtr SendMessage(IntPtr h, uint m, IntPtr w, StringBuilder l);
  [DllImport("user32.dll")] public static extern IntPtr SendMessage(IntPtr h, uint m, IntPtr w, IntPtr l);
  public static List<IntPtr> Tops(uint pid) { var r = new List<IntPtr>(); EnumWindows((h, l) => { uint p; GetWindowThreadProcessId(h, out p); if (p == pid && IsWindowVisible(h)) r.Add(h); return true; }, IntPtr.Zero); return r; }
  public static List<IntPtr> Kids(IntPtr p) { var r = new List<IntPtr>(); EnumChildWindows(p, (h, l) => { r.Add(h); return true; }, IntPtr.Zero); return r; }
  public static string Cls(IntPtr h) { var s = new StringBuilder(256); GetClassName(h, s, 256); return s.ToString(); }
  public static string Txt(IntPtr h) { var s = new StringBuilder(512); GetWindowText(h, s, 512); return s.ToString(); }
}
"@
$dlg = [W32]::Tops($ProcId) | Where-Object { [W32]::Cls($_) -eq '#32770' } | Select-Object -First 1
if (-not $dlg) { 'no dialog'; exit 1 }
"dialog: $([W32]::Txt($dlg))"
$kids = [W32]::Kids($dlg)
$combos = $kids | Where-Object { [W32]::Cls($_) -eq 'ComboBox' }
# the file types: the ComboBox items that name file patterns
$CB_GETCOUNT = 0x146; $CB_GETLBTEXT = 0x148; $WM_SETTEXT = 0x0C; $BM_CLICK = 0xF5
foreach ($c in $combos) {
  $n = [int][W32]::SendMessage($c, $CB_GETCOUNT, [IntPtr]::Zero, [IntPtr]::Zero)
  for ($i = 0; $i -lt $n; $i++) { $sb = New-Object Text.StringBuilder 512; [W32]::SendMessage($c, $CB_GETLBTEXT, [IntPtr]$i, $sb) | Out-Null
    $t = $sb.ToString(); if ($t -like '*(*.*') { "type $i : $t" } }
}
if ($ListOnly) { exit 0 }
Start-Sleep 1
$edit = $kids | Where-Object { [W32]::Cls($_) -eq 'Edit' -and [W32]::GetDlgCtrlID([W32]::GetParent($_)) -eq 1001 } | Select-Object -First 1
if (-not $edit) { $edit = $kids | Where-Object { [W32]::Cls($_) -eq 'Edit' } | Select-Object -First 1 }
[W32]::SendMessage($edit, $WM_SETTEXT, [IntPtr]::Zero, $Path) | Out-Null
"name: $([W32]::Txt($edit))"
$save = $kids | Where-Object { [W32]::Cls($_) -eq 'Button' -and [W32]::GetDlgCtrlID($_) -eq 1 } | Select-Object -First 1
[W32]::SendMessage($save, $BM_CLICK, [IntPtr]::Zero, [IntPtr]::Zero) | Out-Null
'clicked save'
