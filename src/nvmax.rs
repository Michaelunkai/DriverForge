//! NVIDIA max-performance profile (parity with nvmax): after the NVIDIA App/driver step, install or repair the
//! NVIDIA Control Panel, force every NVIDIA driver base-profile setting to maximum performance, apply the
//! Windows gaming settings nvmax checks, then read every value back. Each row is (ok, text); rows use
//! the same labels as nvmax so both verification tables can be compared line by line.
use std::ffi::c_void;
use std::os::windows::process::CommandExt;
use std::process::Command;
use std::thread::sleep;
use std::time::Duration;

const NO_WINDOW: u32 = 0x0800_0000;
const NVCP_STORE_ID: &str = "9NF8H0H7WMLT";
const ATTEMPTS: u32 = 3;

#[link(name = "kernel32")]
extern "system" {
    fn LoadLibraryA(name: *const u8) -> *mut c_void;
    fn GetProcAddress(module: *mut c_void, name: *const u8) -> *mut c_void;
}

// ---------- NVIDIA Profile Inspector (MIT, embedded) ----------
// Low Latency Mode Ultra, CUDA sysmem fallback, Force P2 and a few overlays live in the base profile, but
// DRS_SetSetting returns -160 for them; NVIDIA Profile Inspector's silent import writes them.
const NPI_EXE: &[u8] = include_bytes!("../tools/npi/nvidiaProfileInspector.exe");
const NPI_CFG: &[u8] = include_bytes!("../tools/npi/nvidiaProfileInspector.exe.config");
pub const NPI_SETTINGS: [(u32, u32, &str); 11] = [
    (0x1075D972, 0, "Ansel = Off"),
    (0x208F3F2E, 1, "Shader cache enabled (OpenGL) = On"),
    (0x200AEBFC, 1, "Multi-display/mixed-GPU acceleration = Multiple display performance mode"),
    (0x20403F79, 0, "Texture filtering LOD bias (OpenGL) = 0"),
    (0x002CF156, 0, "Flip indicator overlay = Off"),
    (0x008DF510, 0, "G-SYNC support indicator overlay = Off"),
    (0x10029538, 0, "G-SYNC indicator overlay = Off"),
    (0x10ECECC9, 1, "CUDA Sysmem Fallback Policy = Prefer no sysmem fallback"),
    (0x0005F543, 2, "Low Latency Mode (panel state) = Ultra"),
    (0x10835000, 1, "Ultra Low Latency enabled"),
    (0x50166C5E, 0, "CUDA Force P2 State = Off"),
];

/// (setting id, max-performance value, friendly name) written through NVAPI DRS on the base profile.
pub const MAX_PERF: [(u32, u32, &str); 34] = [
    (0x1057EB71, 1, "Power management mode = Prefer maximum performance"),
    (0x00A879CF, 0x08416747, "Vertical sync = Force off"),
    (0x007BA09E, 1, "Max pre-rendered frames = 1 (lowest latency)"),
    (0x00CE2691, 20, "Texture filtering quality = High performance"),
    (0x00E73211, 1, "Texture filtering anisotropic sample optimization = On"),
    (0x0019BB68, 1, "Texture filtering negative LOD bias = Allow"),
    (0x002ECAF2, 0, "Texture filtering trilinear optimization = On (driver value 0 = On, panel-verified)"),
    (0x20C1221E, 1, "Threaded optimization = On"),
    (0x10835002, 0, "Max frame rate limiter = Off (0)"),
    (0x00667329, 0, "Ambient occlusion = Off"),
    (0x1074C972, 0, "FXAA = Off"),
    (0x20FDD1F9, 0, "OpenGL triple buffering = Off"),
    (0x00198FFF, 1, "Shader cache = On"),
    (0x101E61A9, 16, "Anisotropic filtering level = 16x"),
    (0x10D2BB16, 1, "Anisotropic filtering mode = User defined"),
    (0x206A6582, 0, "OpenGL default swap interval = 0"),
    (0x10835016, 0, "Idle application max FPS limit = None"),
    (0x00AE785C, 0, "PowerThrottle = Off"),
    (0x10111133, 1, "VR pre-rendered frames = 1"),
    (0x0098C1AC, 0, "MFAA = Off"),
    (0x0064B541, 1, "Preferred refresh rate = Highest available"),
    (0x00738E8F, 0, "Texture filtering LOD bias = 0"),
    (0x10A879CF, 4, "G-SYNC application state = Fixed Refresh Rate"),
    (0x10A879AC, 4, "G-SYNC application requested state = Fixed Refresh Rate"),
    (0x1094F1F7, 0, "Monitor Technology: VRR requested state = Off (fixed refresh)"),
    (0x1094F157, 0, "Monitor Technology: VRR global feature = Off"),
    (0x1194F158, 0, "Monitor Technology: G-SYNC globally = Off"),
    (0x2072C5A3, 0, "OpenGL GDI compatibility = Prefer performance"),
    (0x00AC8497, 0xFFFFFFFF, "Shader cache size = Unlimited"),
    (0x20D690F8, 0, "Vulkan/OpenGL present method = Prefer native"),
    (0x0084CD70, 1, "Texture filtering anisotropic filter optimization = On"),
    (0x1068FB9C, 0, "FXAA indicator overlay = Off"),
    (0x1095F16F, 0, "VRR overlay indicator = Off"),
    (0x1095F170, 0, "Autoalign flash indicator = Off"),
];

// ---------- NVAPI DRS ----------
type Status = i32;
type QueryIface = unsafe extern "C" fn(u32) -> *mut c_void;
type EnumFn = unsafe extern "C" fn(*mut c_void, *mut c_void, u32, *mut u32, *mut Setting) -> Status;

#[repr(C)]
struct Setting {
    version: u32,
    name: [u16; 2048],
    id: u32,
    ty: u32,
    loc: u32,
    is_cur_pre: u32,
    is_pre_valid: u32,
    pre: [u32; 1025],
    cur: [u32; 1025],
}
const SETTING_VER: u32 = (std::mem::size_of::<Setting>() as u32) | (1 << 16);

struct Nv {
    session: *mut c_void,
    profile: *mut c_void,
    set: unsafe extern "C" fn(*mut c_void, *mut c_void, *mut Setting) -> Status,
    get: unsafe extern "C" fn(*mut c_void, *mut c_void, u32, *mut Setting) -> Status,
    save_fn: unsafe extern "C" fn(*mut c_void) -> Status,
    name_of: Option<unsafe extern "C" fn(u32, *mut u16) -> Status>,
    enum_fn: Option<EnumFn>,
    destroy: unsafe extern "C" fn(*mut c_void) -> Status,
}

unsafe fn iface<T>(q: QueryIface, id: u32) -> Option<T> {
    let p = q(id);
    if p.is_null() {
        None
    } else {
        Some(std::mem::transmute_copy::<*mut c_void, T>(&p))
    }
}

fn query_iface() -> Option<QueryIface> {
    unsafe {
        let m = LoadLibraryA(c"nvapi64.dll".as_ptr().cast());
        if m.is_null() {
            return None;
        }
        let qp = GetProcAddress(m, c"nvapi_QueryInterface".as_ptr().cast());
        if qp.is_null() {
            None
        } else {
            Some(std::mem::transmute::<*mut c_void, QueryIface>(qp))
        }
    }
}

/// True when the NVIDIA driver's NVAPI library is present (an NVIDIA GPU driver is installed).
pub fn nvidia_present() -> bool {
    query_iface().is_some()
}

fn nv_open() -> Result<Nv, String> {
    let q = query_iface().ok_or("nvapi64.dll not found")?;
    unsafe {
        let init: unsafe extern "C" fn() -> Status = iface(q, 0x0150E828).ok_or("Initialize")?;
        let create: unsafe extern "C" fn(*mut *mut c_void) -> Status = iface(q, 0x0694D52E).ok_or("DRS_CreateSession")?;
        let load: unsafe extern "C" fn(*mut c_void) -> Status = iface(q, 0x375DBD6B).ok_or("DRS_LoadSettings")?;
        let base: unsafe extern "C" fn(*mut c_void, *mut *mut c_void) -> Status = iface(q, 0xDA8466A0).ok_or("DRS_GetBaseProfile")?;
        let set = iface(q, 0x577DD202).ok_or("DRS_SetSetting")?;
        let get = iface(q, 0x73BF8338).ok_or("DRS_GetSetting")?;
        let save = iface(q, 0xFCBC7E14).ok_or("DRS_SaveSettings")?;
        let destroy: unsafe extern "C" fn(*mut c_void) -> Status = iface(q, 0xDAD9CFF8).ok_or("DRS_DestroySession")?;
        let name_of = iface(q, 0xD61CBE6E);
        let enum_fn = iface::<EnumFn>(q, 0xCFD6983E);
        let st = init();
        if st != 0 {
            return Err(format!("NvAPI_Initialize status {st}"));
        }
        let mut session = std::ptr::null_mut();
        let st = create(&mut session);
        if st != 0 {
            return Err(format!("DRS_CreateSession status {st}"));
        }
        // From here the session is owned by `nv`, so every early return destroys it.
        let mut nv = Nv { session, profile: std::ptr::null_mut(), set, get, save_fn: save, name_of, enum_fn, destroy };
        let st = load(session);
        if st != 0 {
            return Err(format!("DRS_LoadSettings status {st}"));
        }
        let st = base(session, &mut nv.profile);
        if st != 0 {
            return Err(format!("DRS_GetBaseProfile status {st}"));
        }
        Ok(nv)
    }
}

impl Nv {
    fn blank(id: u32) -> Box<Setting> {
        // SAFETY: Setting is plain integers/arrays; all-zero is a valid value.
        let mut s: Box<Setting> = Box::new(unsafe { std::mem::zeroed() });
        s.version = SETTING_VER;
        s.id = id;
        s
    }
    fn put(&self, id: u32, val: u32) -> Status {
        let mut s = Self::blank(id);
        s.cur[0] = val; // type 0 = DWORD, location 0 = current profile
        unsafe { (self.set)(self.session, self.profile, &mut *s) }
    }
    fn read(&self, id: u32) -> Result<u32, Status> {
        let mut s = Self::blank(id);
        let st = unsafe { (self.get)(self.session, self.profile, id, &mut *s) };
        if st == 0 { Ok(s.cur[0]) } else { Err(st) }
    }
    fn save(&self) -> Status {
        unsafe { (self.save_fn)(self.session) }
    }
    fn label(&self, id: u32) -> String {
        if let Some(f) = self.name_of {
            let mut buf = vec![0u16; 2048];
            if unsafe { f(id, buf.as_mut_ptr()) } == 0 {
                let n = buf.iter().position(|&c| c == 0).unwrap_or(0);
                return String::from_utf16_lossy(&buf[..n]);
            }
        }
        format!("0x{id:08X}")
    }
    /// Every (id, value) actually stored in the base profile (DRS_EnumSettings).
    fn stored(&self) -> Vec<(u32, u32)> {
        let Some(en) = self.enum_fn else { return vec![] };
        let mut out = vec![];
        for idx in 0..400u32 {
            let mut one = Self::blank(0);
            let mut cnt = 1u32;
            let st = unsafe { en(self.session, self.profile, idx, &mut cnt, &mut *one) };
            if st == 0 && cnt > 0 {
                out.push((one.id, one.cur[0]));
            }
        }
        out
    }
}

impl Drop for Nv {
    fn drop(&mut self) {
        unsafe { (self.destroy)(self.session) };
    }
}

// ---------- helpers ----------
fn sys32(exe: &str) -> String {
    let root = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into());
    format!(r"{root}\System32\{exe}")
}

fn run(cmd: &str, args: &[&str]) -> (bool, String) {
    match Command::new(cmd).args(args).creation_flags(NO_WINDOW).output() {
        Ok(o) => {
            let mut s = String::from_utf8_lossy(&o.stdout).into_owned();
            s.push_str(&String::from_utf8_lossy(&o.stderr));
            (o.status.success(), s)
        }
        Err(e) => (false, e.to_string()),
    }
}

fn ps(script: &str) -> (bool, String) {
    run(&sys32(r"WindowsPowerShell\v1.0\powershell.exe"), &["-NoProfile", "-NonInteractive", "-Command", script])
}

fn winget_path() -> String {
    let base = std::env::var("LOCALAPPDATA").unwrap_or_default();
    let p = format!(r"{base}\Microsoft\WindowsApps\winget.exe");
    if std::path::Path::new(&p).exists() { p } else { "winget".into() }
}

fn nvcp_version() -> Option<String> {
    let (_, out) = ps("(Get-AppxPackage -AllUsers NVIDIACorp.NVIDIAControlPanel | Sort-Object Version -Descending | Select-Object -First 1).Version");
    let v = out.trim().to_string();
    if v.is_empty() || v.contains("rror") { None } else { Some(v) }
}

/// "Installed correctly" = package registered, status Ok, and nvcplui.exe present on disk.
fn nvcp_healthy() -> bool {
    let (_, out) = ps("$p = Get-AppxPackage -AllUsers NVIDIACorp.NVIDIAControlPanel | Sort-Object Version -Descending | Select-Object -First 1; if ($p -and $p.Status -eq 'Ok' -and -not $p.IsFramework -and (Test-Path (Join-Path $p.InstallLocation 'nvcplui.exe'))) { 'HEALTHY' } else { 'BROKEN' }");
    out.contains("HEALTHY")
}

// ---------- steps ----------
/// Install/upgrade the NVIDIA Control Panel (Store app); repair ladder until healthy.
fn step_nvcp() -> (bool, String) {
    const LADDER: [&str; 4] = [
        "Add-AppxPackage -RegisterByFamilyName -MainPackage Microsoft.DesktopAppInstaller_8wekyb3d8bbwe -ErrorAction SilentlyContinue",
        "Get-AppxPackage -AllUsers NVIDIACorp.NVIDIAControlPanel | Remove-AppxPackage -AllUsers -ErrorAction SilentlyContinue",
        "Get-AppxPackage -AllUsers NVIDIACorp.NVIDIAControlPanel | ForEach-Object { Add-AppxPackage -DisableDevelopmentMode -Register (Join-Path $_.InstallLocation 'AppxManifest.xml') -ErrorAction SilentlyContinue }",
        "Get-AppxPackage NVIDIACorp.NVIDIAControlPanel | Reset-AppxPackage -ErrorAction SilentlyContinue",
    ];
    let w = winget_path();
    let mut last = String::new();
    for i in 0..ATTEMPTS + 2 {
        let verb = if nvcp_healthy() { "upgrade" } else { "install" };
        let mut args = vec![verb, "--id", NVCP_STORE_ID, "--source", "msstore", "--accept-package-agreements", "--accept-source-agreements", "--disable-interactivity"];
        if verb == "install" {
            args.push("--force");
        }
        let (_, out) = run(&w, &args);
        last = out.lines().map(str::trim).rev().find(|l| !l.is_empty()).unwrap_or("").to_string();
        if nvcp_healthy() {
            return (true, format!("NVIDIA Control Panel {} installed and healthy", nvcp_version().unwrap_or_default()));
        }
        crate::log::warn(&format!("nvmax: NVIDIA Control Panel attempt {} not healthy: {last}", i + 1));
        let _ = ps(LADDER[i as usize % LADDER.len()]);
        if nvcp_healthy() {
            return (true, format!("NVIDIA Control Panel {} repaired and healthy", nvcp_version().unwrap_or_default()));
        }
        sleep(Duration::from_secs(3));
    }
    (false, format!("NVIDIA Control Panel could not be installed correctly: {last}"))
}

/// Profile Inspector .nip (UTF-16LE with BOM) importing every NPI_SETTINGS value into the base profile.
pub fn npi_nip_bytes() -> Vec<u8> {
    let mut xml = String::from("<?xml version=\"1.0\" encoding=\"utf-16\"?><ArrayOfProfile><Profile><ProfileName>Base Profile</ProfileName><Executeables /><Settings>");
    for (id, v, _) in NPI_SETTINGS {
        xml.push_str(&format!("<ProfileSetting><SettingNameInfo /><SettingID>{id}</SettingID><SettingValue>{v}</SettingValue><ValueType>Dword</ValueType></ProfileSetting>"));
    }
    xml.push_str("</Settings></Profile></ArrayOfProfile>");
    let mut bytes = vec![0xFF, 0xFE];
    for u in xml.encode_utf16() {
        bytes.extend_from_slice(&u.to_le_bytes());
    }
    bytes
}

/// A value nvmax counts as OK: equal, or unset when the wanted value is the driver default 0.
pub fn npi_ok(got: Option<u32>, want: u32) -> bool {
    got == Some(want) || (got.is_none() && want == 0)
}

fn npi_rows() -> Vec<(bool, String)> {
    let have = nv_open().map(|nv| nv.stored()).unwrap_or_default();
    NPI_SETTINGS
        .iter()
        .map(|&(id, want, name)| {
            let got = have.iter().find(|(i, _)| *i == id).map(|(_, v)| *v);
            (npi_ok(got, want), format!("{name}: {}", got.map_or("unset".into(), |v| v.to_string())))
        })
        .collect()
}

/// Write NPI to a private folder under DriverForge's state dir (never %TEMP%), import, verify, delete.
fn step_npi() -> Vec<(bool, String)> {
    let dir = crate::log::state_dir().join("nvmax-npi");
    let _ = std::fs::remove_dir_all(&dir);
    let exe = dir.join("nvidiaProfileInspector.exe");
    let nip = dir.join("driverforge.nip");
    let wrote = std::fs::create_dir_all(&dir).is_ok()
        && std::fs::write(&exe, NPI_EXE).is_ok()
        && std::fs::write(dir.join("nvidiaProfileInspector.exe.config"), NPI_CFG).is_ok()
        && std::fs::write(&nip, npi_nip_bytes()).is_ok();
    if !wrote {
        let _ = std::fs::remove_dir_all(&dir);
        return vec![(false, format!("NVIDIA Profile Inspector could not be written to {}", dir.display()))];
    }
    let mut rows = vec![];
    for _ in 0..ATTEMPTS {
        let _ = Command::new(&exe).arg("-silentImport").arg(&nip).creation_flags(NO_WINDOW).output();
        rows = npi_rows();
        if rows.iter().all(|r| r.0) {
            break;
        }
        sleep(Duration::from_secs(2));
    }
    let _ = std::fs::remove_dir_all(&dir);
    rows
}

/// Set every MAX_PERF value through NVAPI, save, then read each back.
fn step_nv() -> Vec<(bool, String)> {
    let mut rows = Vec::new();
    for attempt in 1..=ATTEMPTS {
        rows.clear();
        let nv = match nv_open() {
            Ok(n) => n,
            Err(e) => {
                rows.push((false, format!("NVAPI open: {e}")));
                sleep(Duration::from_secs(2));
                continue;
            }
        };
        let mut set_fail = vec![];
        for &(id, val, what) in &MAX_PERF {
            let st = nv.put(id, val);
            if st != 0 {
                set_fail.push(format!("{what}: set status {st}"));
            }
        }
        let sv = nv.save();
        if sv != 0 {
            set_fail.push(format!("DRS_SaveSettings status {sv}"));
        }
        for &(id, val, what) in &MAX_PERF {
            match nv.read(id) {
                Ok(v) if v == val => rows.push((true, format!("{what}: {v} [{}]", nv.label(id)))),
                Ok(v) => rows.push((false, format!("{what}: read {v} want {val}"))),
                Err(s) => rows.push((false, format!("{what}: read failed status {s}"))),
            }
        }
        if rows.iter().all(|r| r.0) {
            return rows;
        }
        crate::log::warn(&format!("nvmax: NVAPI attempt {attempt} had failures ({})", set_fail.join("; ")));
        sleep(Duration::from_secs(2));
    }
    rows
}

/// nvmax's power-plan rule (shared with perf.rs owner): OK when the active plan is an Ultimate/Max
/// Performance plan or AMD Ryzen High Performance (pinned by group policy on this PC). Read-only.
pub fn power_plan_ok(getactive: &str) -> bool {
    let l = getactive.to_lowercase();
    l.contains("ultimate") || l.contains("max performance") || l.contains("814bc901-0b5b-4f64-8775-46c248fdbfcc")
}

fn parse_hex_tail(line: &str) -> Option<u32> {
    let h = line.rsplit("0x").next()?;
    u32::from_str_radix(h.trim(), 16).ok()
}

/// Force one power-plan AC value on the active plan and read it back (re-applies the current plan only).
fn plan_value(rows: &mut Vec<(bool, String)>, sub: &str, setting: &str, want: u32, what: &str) {
    let pc = sys32("powercfg.exe");
    run(&pc, &["/setacvalueindex", "SCHEME_CURRENT", sub, setting, &want.to_string()]);
    run(&pc, &["/setactive", "SCHEME_CURRENT"]);
    let (_, q) = run(&pc, &["/query", "SCHEME_CURRENT", sub, setting]);
    let got = q.lines().find(|l| l.contains("Current AC Power Setting Index")).and_then(parse_hex_tail);
    rows.push((got == Some(want), format!("{what}: {got:?}")));
}

/// Set a REG_DWORD and read it back through `reg query`.
fn reg_dword(rows: &mut Vec<(bool, String)>, key: &str, name: &str, want: u32, what: &str) {
    let reg = sys32("reg.exe");
    run(&reg, &["add", key, "/v", name, "/t", "REG_DWORD", "/d", &want.to_string(), "/f"]);
    let (_, q) = run(&reg, &["query", key, "/v", name]);
    let got = q.lines().find(|l| l.contains(name)).and_then(parse_hex_tail);
    rows.push((got == Some(want), format!("{what}: {got:?}")));
}

fn step_windows() -> Vec<(bool, String)> {
    let mut rows = Vec::new();
    let (_, cur) = run(&sys32("powercfg.exe"), &["/getactivescheme"]);
    rows.push((power_plan_ok(&cur), format!("Power plan: {}", cur.trim())));
    reg_dword(&mut rows, r"HKCU\System\GameConfigStore", "GameDVR_Enabled", 0, "Game DVR background recording = Off");
    reg_dword(&mut rows, r"HKCU\System\GameConfigStore", "GameDVR_FSEBehaviorMode", 2, "Fullscreen optimizations = Off (FSE behavior mode 2)");
    reg_dword(&mut rows, r"HKCU\System\GameConfigStore", "GameDVR_HonorUserFSEBehaviorMode", 1, "Honor user fullscreen behavior = On");
    reg_dword(&mut rows, r"HKCU\System\GameConfigStore", "GameDVR_DXGIHonorFSEWindowsCompatible", 1, "DXGI honor FSE compatibility = On");
    reg_dword(&mut rows, r"HKCU\Software\Microsoft\Windows\CurrentVersion\GameDVR", "AppCaptureEnabled", 0, "Game Bar app capture = Off");
    reg_dword(&mut rows, r"HKLM\SYSTEM\CurrentControlSet\Control\Power\PowerThrottling", "PowerThrottlingOff", 1, "Windows power throttling = Off");
    reg_dword(&mut rows, r"HKLM\SOFTWARE\Microsoft\Windows NT\CurrentVersion\Multimedia\SystemProfile", "SystemResponsiveness", 0, "Multimedia system responsiveness = 0 (max foreground priority)");
    plan_value(&mut rows, "SUB_PROCESSOR", "PROCTHROTTLEMIN", 100, "Minimum processor state = 100%");
    plan_value(&mut rows, "SUB_PROCESSOR", "PROCTHROTTLEMAX", 100, "Maximum processor state = 100%");
    plan_value(&mut rows, "SUB_PCIEXPRESS", "ASPM", 0, "PCI Express link state power management = Off");
    reg_dword(&mut rows, r"HKLM\SYSTEM\CurrentControlSet\Control\GraphicsDrivers", "HwSchMode", 2, "Hardware-accelerated GPU scheduling = On (HwSchMode=2)");
    reg_dword(&mut rows, r"HKCU\Software\Microsoft\GameBar", "AutoGameModeEnabled", 1, "Game Mode = On");
    rows
}

/// Full nvmax-parity pass. Empty when no NVIDIA driver is installed (nothing to tune).
/// Order matters: Control Panel, then the Profile Inspector import, then NVAPI (a DRS session opened
/// before the import would save its stale copy over the imported values).
pub fn apply() -> Vec<(bool, String)> {
    if !nvidia_present() {
        return vec![];
    }
    let mut all = vec![step_nvcp()];
    all.extend(step_npi());
    all.extend(step_nv());
    all.extend(step_windows());
    all
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn setting_struct_matches_nvapi_layout() {
        assert_eq!(std::mem::size_of::<Setting>(), 12320);
        assert_eq!(SETTING_VER, 12320 | (1 << 16));
    }

    #[test]
    fn apply_lists_have_no_duplicate_ids() {
        let mut ids: Vec<u32> = MAX_PERF.iter().map(|r| r.0).chain(NPI_SETTINGS.iter().map(|r| r.0)).collect();
        ids.sort_unstable();
        let n = ids.len();
        ids.dedup();
        assert_eq!(n, ids.len());
        assert_eq!(n, 45);
    }

    #[test]
    fn power_plan_rule() {
        assert!(power_plan_ok("Power Scheme GUID: 814bc901-0b5b-4f64-8775-46c248fdbfcc  (AMD Ryzen High Performance)"));
        assert!(power_plan_ok("Power Scheme GUID: c2803370-d9ce-47f8-860e-e1a0c3570123  (Ultimate Performance)"));
        assert!(!power_plan_ok("Power Scheme GUID: 381b4222-f694-41f0-9685-ff5bb260df2e  (Balanced)"));
    }

    #[test]
    fn npi_ok_rule_and_nip_encoding() {
        assert!(npi_ok(Some(2), 2));
        assert!(npi_ok(None, 0));
        assert!(!npi_ok(None, 1));
        assert!(!npi_ok(Some(0), 1));
        let b = npi_nip_bytes();
        assert_eq!(&b[..2], &[0xFF, 0xFE]);
        let s = String::from_utf16(&b[2..].chunks(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect::<Vec<_>>()).unwrap();
        assert!(s.contains("<SettingID>390467</SettingID><SettingValue>2</SettingValue>"));
        assert_eq!(s.matches("<ProfileSetting>").count(), 11);
    }

    #[test]
    fn hex_tail_parses_reg_and_powercfg() {
        assert_eq!(parse_hex_tail("    GameDVR_Enabled    REG_DWORD    0x0"), Some(0));
        assert_eq!(parse_hex_tail("    Current AC Power Setting Index: 0x00000064"), Some(100));
        assert_eq!(parse_hex_tail("garbage"), None);
    }
}
