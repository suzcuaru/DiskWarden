// Windows-only диагностика: на других ОС собирается заглушка.
#[cfg(not(windows))]
fn main() {
    eprintln!("wmi_test — диагностика доступна только в Windows");
    std::process::exit(1);
}

#[cfg(windows)]
fn main() {
    imp::main();
}

#[cfg(windows)]
mod imp {
    // диагностика: сырые WMI SMART-атрибуты (cargo run --bin wmi_test)
    use serde::Deserialize;
    #[allow(non_snake_case)]
    #[derive(Deserialize)]
    struct PredictData {
        InstanceName: String,
        VendorSpecific: Vec<u8>,
    }

    pub fn main() {
        let com = wmi::COMLibrary::new().unwrap();
        let wmi = wmi::WMIConnection::with_namespace_path(r"ROOT\WMI", com).unwrap();
        let rows: Vec<PredictData> = wmi
            .raw_query("SELECT InstanceName, VendorSpecific FROM MSStorageDriver_FailurePredictData")
            .unwrap();
        for r in &rows {
            println!("=== {}", r.InstanceName);
            let v = &r.VendorSpecific;
            println!("len={}", v.len());
            for i in 0..30 {
                let o = 2 + i * 12;
                if o + 12 <= v.len() && v[o] != 0 {
                    let mut b = [0u8; 8];
                    b[..6].copy_from_slice(&v[o + 6..o + 12]);
                    let raw = u64::from_le_bytes(b);
                    println!(
                        "  id={:3} val={:3} worst={:3} thr={:3} raw={} (hex {:016X})",
                        v[o], v[o + 3], v[o + 4], v[o + 5], raw, raw
                    );
                }
            }
        }
    }

}
