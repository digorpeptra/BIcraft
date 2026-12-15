# Lists a process's visible top-level windows, saves a picture of each (PrintWindow: what the
# window draws, no screen capture), or closes the ones whose title matches (WM_CLOSE).
# usage: windows.ps1 -ProcId 1234 [-Shot DIR] [-Close "title*"]
param([int]$ProcId, [string]$Shot = '', [string]$Close = '')
Add-Type -ReferencedAssemblies System.Drawing -TypeDefinition @"
using System; using System.Text; using System.Collections.Generic; using System.Drawing; using System.Drawing.Imaging; using System.Runtime.InteropServices;
public class OracleWin {
  public delegate bool EnumProc(IntPtr h, IntPtr l);
  [DllImport("user32.dll")] public static extern bool EnumWindows(EnumProc f, IntPtr l);
  [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr h, out uint pid);
  [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr h);
  [DllImport("user32.dll", CharSet=CharSet.Unicode)] public static extern int GetWindowText(IntPtr h, StringBuilder s, int n);
  [DllImport("user32.dll", CharSet=CharSet.Unicode)] public static extern int GetClassName(IntPtr h, StringBuilder s, int n);
  [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out RECT r);
  [DllImport("user32.dll")] public static extern bool PrintWindow(IntPtr h, IntPtr dc, uint f);
  [DllImport("user32.dll")] public static extern IntPtr SendMessage(IntPtr h, uint m, IntPtr w, IntPtr l);
  public struct RECT { public int L, T, R, B; }
  public static List<IntPtr> Tops(uint pid) { var r = new List<IntPtr>(); EnumWindows((h, l) => { uint p; GetWindowThreadProcessId(h, out p); if (p == pid && IsWindowVisible(h)) r.Add(h); return true; }, IntPtr.Zero); return r; }
  public static string Txt(IntPtr h) { var s = new StringBuilder(512); GetWindowText(h, s, 512); return s.ToString(); }
  public static string Cls(IntPtr h) { var s = new StringBuilder(256); GetClassName(h, s, 256); return s.ToString(); }
  public static void Save(IntPtr h, string path) { RECT r; GetWindowRect(h, out r); var b = new Bitmap(Math.Max(1, r.R - r.L), Math.Max(1, r.B - r.T)); using (var g = Graphics.FromImage(b)) { var dc = g.GetHdc(); PrintWindow(h, dc, 2); g.ReleaseHdc(dc); } b.Save(path, ImageFormat.Png); }
}
"@
$i = 0
foreach ($h in [OracleWin]::Tops($ProcId)) {
  $i++
  $title = [OracleWin]::Txt($h)
  "$i [$([OracleWin]::Cls($h))] $title"
  if ($Shot) { New-Item -ItemType Directory -Force $Shot | Out-Null; [OracleWin]::Save($h, (Join-Path $Shot "win$i.png")) }
  if ($Close -and $title -like $Close) { [OracleWin]::SendMessage($h, 0x10, [IntPtr]::Zero, [IntPtr]::Zero) | Out-Null; "  closed" }
}
