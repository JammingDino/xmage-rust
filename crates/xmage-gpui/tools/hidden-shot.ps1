# Launch xmage-gpui on a separate, never-shown Win32 desktop and PrintWindow it to a PNG.
# Nothing appears on the user's desktop. The child inherits this process's environment
# (e.g. XMAGE_CLIENT_TOML). Must run under Windows PowerShell 5.1:
#   powershell.exe -NoProfile -ExecutionPolicy Bypass -File hidden-shot.ps1 EXE OUT.png [SECONDS] ["EXE ARGS"]
param([string]$Exe, [string]$Out, [int]$Seconds = 10, [string]$ExeArgs = "")
$src = @'
using System; using System.Runtime.InteropServices; using System.Text; using System.Drawing; using System.Drawing.Imaging; using System.Threading;
public static class HiddenShot {
  [DllImport("user32.dll", SetLastError=true, CharSet=CharSet.Unicode)] static extern IntPtr CreateDesktop(string n, IntPtr d, IntPtr m, int f, uint a, IntPtr s);
  [DllImport("user32.dll")] static extern bool CloseDesktop(IntPtr h);
  [DllImport("user32.dll", SetLastError=true)] static extern bool SetThreadDesktop(IntPtr h);
  delegate bool EnumProc(IntPtr h, IntPtr l);
  [DllImport("user32.dll")] static extern bool EnumDesktopWindows(IntPtr d, EnumProc f, IntPtr l);
  [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr h, out uint pid);
  [DllImport("user32.dll")] static extern bool IsWindowVisible(IntPtr h);
  [DllImport("user32.dll")] static extern bool GetWindowRect(IntPtr h, out RECT r);
  [DllImport("user32.dll")] static extern bool PrintWindow(IntPtr h, IntPtr hdc, uint f);
  [DllImport("user32.dll", CharSet=CharSet.Unicode)] static extern int GetWindowText(IntPtr h, StringBuilder s, int n);
  [StructLayout(LayoutKind.Sequential)] public struct RECT { public int L,T,R,B; }
  [StructLayout(LayoutKind.Sequential, CharSet=CharSet.Unicode)] struct SI { public int cb; public string r; public string desk; public string title; public int x,y,xs,ys,xc,yc,fill,flags; public short sw, r2; public IntPtr r3, i, o, e; }
  [StructLayout(LayoutKind.Sequential)] struct PI { public IntPtr hp, ht; public int pid, tid; }
  [DllImport("kernel32.dll", SetLastError=true, CharSet=CharSet.Unicode)] static extern bool CreateProcess(string a, StringBuilder c, IntPtr pa, IntPtr ta, bool inh, uint f, IntPtr env, string dir, ref SI si, out PI pi);
  [DllImport("kernel32.dll")] static extern bool TerminateProcess(IntPtr h, uint c);
  public static string Run(string exe, string exeArgs, string dir, string outPng, int seconds) {
    IntPtr desk = CreateDesktop("xmage-hidden-shot", IntPtr.Zero, IntPtr.Zero, 0, 0x10000000, IntPtr.Zero);
    if (desk == IntPtr.Zero) return "CreateDesktop failed " + Marshal.GetLastWin32Error();
    var si = new SI(); si.cb = Marshal.SizeOf(si); si.desk = "xmage-hidden-shot";
    PI pi;
    if (!CreateProcess(null, new StringBuilder("\"" + exe + "\" " + exeArgs), IntPtr.Zero, IntPtr.Zero, false, 0, IntPtr.Zero, dir, ref si, out pi)) { CloseDesktop(desk); return "CreateProcess failed " + Marshal.GetLastWin32Error(); }
    string result = "pid=" + pi.pid + " args='" + exeArgs + "' ";
    try {
      Thread.Sleep(seconds * 1000);
      var t = new Thread(() => {
        if (!SetThreadDesktop(desk)) { result += "SetThreadDesktop failed " + Marshal.GetLastWin32Error(); return; }
        IntPtr found = IntPtr.Zero; var sb = new StringBuilder();
        EnumDesktopWindows(desk, (h, l) => { uint p; GetWindowThreadProcessId(h, out p); var tt = new StringBuilder(256); GetWindowText(h, tt, 256);
          if (p == pi.pid) sb.Append(string.Format("[{0:x} vis={1} '{2}'] ", h.ToInt64(), IsWindowVisible(h), tt));
          if (p == pi.pid && IsWindowVisible(h) && tt.ToString() == "XMage") found = h; return true; }, IntPtr.Zero);
        result += "windows: " + sb;
        if (found == IntPtr.Zero) { result += "-> no XMage window"; return; }
        RECT r; GetWindowRect(found, out r);
        int w = r.R - r.L, hh = r.B - r.T;
        using (var bmp = new Bitmap(w, hh, PixelFormat.Format32bppArgb)) {
          using (var g = Graphics.FromImage(bmp)) { IntPtr hdc = g.GetHdc(); bool ok = PrintWindow(found, hdc, 2); g.ReleaseHdc(hdc); result += "PrintWindow=" + ok; }
          long sum = 0; int n = 0; var colours = new System.Collections.Generic.HashSet<int>();
          for (int y = 0; y < hh; y += 7) for (int x = 0; x < w; x += 7) { var c = bmp.GetPixel(x, y); sum += c.R + c.G + c.B; n++; colours.Add(c.ToArgb()); }
          bmp.Save(outPng, ImageFormat.Png);
          result += string.Format(" size={0}x{1} meanRGB={2:F1} distinctColours={3}", w, hh, (double)sum / n / 3, colours.Count);
        }
      });
      t.Start(); t.Join();
    } finally { TerminateProcess(pi.hp, 0); Thread.Sleep(500); CloseDesktop(desk); }
    return result;
  }
}
'@
Add-Type -TypeDefinition $src -ReferencedAssemblies System.Drawing
Write-Output ([HiddenShot]::Run($Exe, $ExeArgs, (Split-Path $Exe), $Out, $Seconds))
