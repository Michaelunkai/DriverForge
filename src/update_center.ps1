# Asks GIGABYTE's own Control Center library for the live Update Center list (no window, nothing is clicked).
# Output: one line "LIST <json>" per list, or "ERROR <reason>".
$ErrorActionPreference = 'Stop'; $env:LIB = $null; $env:INCLUDE = $null
[Console]::OutputEncoding = New-Object Text.UTF8Encoding $false
try {
Add-Type -ReferencedAssemblies PresentationFramework, PresentationCore, WindowsBase, System.Xaml, System.Core -TypeDefinition @'
using System; using System.Collections; using System.IO; using System.Linq; using System.Linq.Expressions; using System.Reflection;
public static class UpdateCenter {
  static readonly string G = Path.Combine(Environment.GetEnvironmentVariable("ProgramW6432") ?? @"C:\Program Files", @"GIGABYTE\Control Center");
  const BindingFlags F = BindingFlags.Public | BindingFlags.NonPublic | BindingFlags.Instance | BindingFlags.Static;
  static TextWriter Out;
  public static bool Seen;
  static Assembly Resolve(object s, ResolveEventArgs e) {
    var n = new AssemblyName(e.Name).Name;
    foreach (var d in new[] { G + @"\Lib\GBT_MB_Update", G }.Concat(Directory.GetDirectories(G + @"\Lib")))
      foreach (var x in new[] { ".dll", ".exe" }) { var p = Path.Combine(d, n + x); if (File.Exists(p)) return Assembly.LoadFrom(p); }
    return null;
  }
  public static void On(object list) {
    foreach (var dev in (IEnumerable)list) {
      var ext = dev.GetType().GetProperty("Ext_Desp", F).GetValue(dev, null) as IDictionary;
      if (ext != null && ext.Contains("Update_List")) { Seen = true; Out.WriteLine("LIST " + Convert.ToString(ext["Update_List"]).Replace("\r", " ").Replace("\n", " ")); }
    }
  }
  public static void Run() {
    AppDomain.CurrentDomain.AssemblyResolve += Resolve;
    Out = Console.Out; // kept before the library's own chatter is silenced
    Console.SetOut(TextWriter.Null);
    Directory.SetCurrentDirectory(G);
    if (System.Windows.Application.Current == null) new System.Windows.Application();
    var t = Assembly.LoadFrom(G + @"\Lib\GBT_MB_Update\GBT_MB_Update.dll").GetType("GBT_MB_Update.GBT_MB_UpdateControl", true);
    var c = Activator.CreateInstance(t);
    var ev = t.GetEvent("UI_Event", F);
    var p = Expression.Parameter(ev.EventHandlerType.GetMethod("Invoke").GetParameters()[0].ParameterType);
    var call = Expression.Call(typeof(UpdateCenter).GetMethod("On"), Expression.Convert(p, typeof(object)));
    ev.AddEventHandler(c, Expression.Lambda(ev.EventHandlerType, call, p).Compile());
    t.GetMethod("gettingAllUpdatesList", F).Invoke(c, new object[] { true });
    Out.Flush();
  }
}
'@
[UpdateCenter]::Run()
if (-not [UpdateCenter]::Seen) { [Console]::Error.WriteLine('no list'); exit 2 }
} catch { $e = $_.Exception; while ($e.InnerException) { $e = $e.InnerException }; [Console]::Error.WriteLine("ERROR $($e.Message)"); exit 1 }
[Environment]::Exit(0)
