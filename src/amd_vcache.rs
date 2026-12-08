//! AMD 3D V-Cache optimizer driver (amd3dvcache.inf, shipped inside the AMD chipset package).
//! Only X3D Ryzen CPUs get it; everything else is skipped cleanly.

#[derive(Debug, PartialEq, Eq, Clone)]
pub enum Plan {
    /// Install/refresh the V-Cache driver (via the chipset package).
    Install,
    /// X3D CPU and driver already present.
    AlreadyPresent,
    /// Not an X3D CPU: nothing to do (reason text for the log).
    Skip(String),
}

/// True for AMD Ryzen X3D parts (e.g. "AMD Ryzen 7 9800X3D 8-Core Processor").
pub fn is_x3d(cpu_name: &str) -> bool {
    let n = cpu_name.to_ascii_uppercase();
    n.contains("AMD") && n.contains("RYZEN") && n.contains("X3D")
}

pub fn plan(cpu_name: &str, driver_present: bool) -> Plan {
    if !is_x3d(cpu_name) {
        return Plan::Skip(format!("CPU '{}' is not X3D; 3D V-Cache driver not needed", cpu_name.trim()));
    }
    if driver_present { Plan::AlreadyPresent } else { Plan::Install }
}

pub fn cpu_name() -> Option<String> {
    use winreg::{enums::*, RegKey};
    RegKey::predef(HKEY_LOCAL_MACHINE)
        .open_subkey("HARDWARE\\DESCRIPTION\\System\\CentralProcessor\\0")
        .ok()?
        .get_value::<String, _>("ProcessorNameString")
        .ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn x3d_branch_installs_or_is_present() {
        let n = "AMD Ryzen 7 9800X3D 8-Core Processor";
        assert!(is_x3d(n));
        assert!(is_x3d("AMD Ryzen 9 7950X3D 16-Core Processor"));
        assert_eq!(plan(n, false), Plan::Install);
        assert_eq!(plan(n, true), Plan::AlreadyPresent);
    }

    #[test]
    fn non_x3d_branch_skips_cleanly() {
        for n in ["AMD Ryzen 7 9700X 8-Core Processor", "Intel(R) Core(TM) i9-14900K", ""] {
            assert!(!is_x3d(n));
            assert!(matches!(plan(n, false), Plan::Skip(_)));
            assert!(matches!(plan(n, true), Plan::Skip(_)));
        }
    }
}
