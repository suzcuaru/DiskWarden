// Windows-only диагностика: на других ОС собирается заглушка.
#[cfg(not(windows))]
fn main() {
    eprintln!("smart_probe — диагностика доступна только в Windows");
    std::process::exit(1);
}

#[cfg(windows)]
fn main() {
    imp::main();
}

#[cfg(windows)]
mod imp {
    // Диагностика: сырой дамп SMART со всех механизмов (cargo run --bin smart_probe).
    // Вывод сравнивается с эталоном CrystalDiskInfo.
    #![allow(non_snake_case)]
    use serde::Deserialize;
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::{CloseHandle, HANDLE};
    use windows::Win32::Storage::FileSystem::{CreateFileW, OPEN_EXISTING, FILE_SHARE_READ, FILE_SHARE_WRITE};
    use windows::Win32::System::IO::DeviceIoControl;
    use windows::Win32::System::Ioctl::{
        IOCTL_STORAGE_PREDICT_FAILURE, PropertyStandardQuery, STORAGE_PREDICT_FAILURE,
        STORAGE_PROPERTY_QUERY, STORAGE_PROTOCOL_DATA_DESCRIPTOR, STORAGE_PROTOCOL_SPECIFIC_DATA,
    };

    fn open_acc(n: u32, access: u32) -> Result<HANDLE, String> {
        let path: Vec<u16> = format!(r"\\.\PhysicalDrive{n}").encode_utf16().chain(std::iter::once(0)).collect();
        let h = unsafe {
            CreateFileW(
                PCWSTR(path.as_ptr()),
                access,
                FILE_SHARE_READ | FILE_SHARE_WRITE,
                None,
                OPEN_EXISTING,
                Default::default(),
                HANDLE::default(),
            )
        };
        match h {
            Ok(h) if !h.is_invalid() => Ok(h),
            Ok(_) => Err("invalid handle".into()),
            Err(e) => Err(e.to_string()),
        }
    }

    fn result(r: windows::core::Result<()>) -> String {
        r.as_ref().map(|_| "OK".to_string()).map_err(|e| e.to_string()).unwrap_or_else(|e| e)
    }

    fn hex(data: &[u8]) {
        for (i, row) in data.chunks(32).enumerate() {
            print!("  {:02X}: ", i * 32);
            for b in row {
                print!("{b:02X} ");
            }
            println!();
        }
    }

    fn dump_attrs(data: &[u8]) {
        // 512-байтная страница SMART: 2 байта версии, затем 30 записей по 12:
        // id, flags(2), value, worst, raw(6), reserved.
        for i in 0..30 {
            let o = 2 + i * 12;
            if o + 12 > data.len() || data[o] == 0 {
                continue;
            }
            let r = &data[o + 5..o + 11];
            println!(
                "  id={:3} flags={:02X}{:02X} val={:3} worst={:3} raw6={:02X} {:02X} {:02X} {:02X} {:02X} {:02X}  le48={}",
                data[o], data[o + 1], data[o + 2], data[o + 3], data[o + 4],
                r[0], r[1], r[2], r[3], r[4], r[5],
                u64::from_le_bytes([r[0], r[1], r[2], r[3], r[4], r[5], 0, 0]),
            );
        }
    }

    unsafe fn temperature(h: HANDLE) {
        let q = STORAGE_PROPERTY_QUERY {
            PropertyId: windows::Win32::System::Ioctl::StorageDeviceTemperatureProperty,
            QueryType: PropertyStandardQuery,
            AdditionalParameters: [0],
        };
        let mut out = [0u8; 1024];
        let mut ret = 0u32;
        let ok = DeviceIoControl(
            h,
            0x2D1400,
            Some(&q as *const _ as *const _),
            std::mem::size_of::<STORAGE_PROPERTY_QUERY>() as u32,
            Some(out.as_mut_ptr() as *mut _),
            out.len() as u32,
            Some(&mut ret),
            None,
        );
        if ok.is_err() {
            println!("-- TemperatureProperty: {}", result(ok));
            return;
        }
        let count = u32::from_le_bytes([out[8], out[9], out[10], out[11]]);
        println!("-- TemperatureProperty: OK, count={count}");
        for i in 0..(count as usize).min(3) {
            let e = &out[12 + i * 12..12 + i * 12 + 12];
            let k = u16::from_le_bytes([e[2], e[3]]);
            println!(
                "   [{i}] index={} temp={}  (raw {:02X} {:02X} {:02X} {:02X} {:02X} {:02X} {:02X} {:02X})",
                e[0], k, e[0], e[1], e[2], e[3], e[4], e[5], e[6], e[7]
            );
        }
    }

    unsafe fn predict(h: HANDLE) {
        let mut pred = STORAGE_PREDICT_FAILURE::default();
        let mut ret = 0u32;
        let ok = DeviceIoControl(
            h,
            IOCTL_STORAGE_PREDICT_FAILURE,
            None,
            0,
            Some(&mut pred as *mut _ as *mut _),
            std::mem::size_of::<STORAGE_PREDICT_FAILURE>() as u32,
            Some(&mut ret),
            None,
        );
        if ok.is_err() {
            println!("-- IOCTL_STORAGE_PREDICT_FAILURE: {}", result(ok));
            return;
        }
        println!("-- IOCTL_STORAGE_PREDICT_FAILURE: OK predict={} ret={ret}", pred.PredictFailure);
        dump_attrs(&pred.VendorSpecific);
    }

    unsafe fn nvme(h: HANDLE, label: &str, sub4: u32, len: u32, in_hdr: usize, dtype: u32, outsz: usize, off: u32) {
        let pd = STORAGE_PROTOCOL_SPECIFIC_DATA {
            ProtocolType: windows::Win32::System::Ioctl::ProtocolTypeNvme,
            DataType: dtype,
            ProtocolDataRequestValue: 0x02,
            ProtocolDataRequestSubValue: 0,
            ProtocolDataRequestSubValue4: sub4,
            ProtocolDataOffset: off,
            ProtocolDataLength: len,
            ..Default::default()
        };
        let q_sz = in_hdr + std::mem::size_of::<STORAGE_PROTOCOL_SPECIFIC_DATA>();
        let mut qbuf = vec![0u8; q_sz];
        let q = STORAGE_PROPERTY_QUERY {
            PropertyId: windows::Win32::System::Ioctl::StorageDeviceProtocolSpecificProperty,
            QueryType: PropertyStandardQuery,
            AdditionalParameters: [0],
        };
        std::ptr::copy_nonoverlapping(&q as *const _ as *const u8, qbuf.as_mut_ptr(), in_hdr);
        std::ptr::copy_nonoverlapping(&pd as *const _ as *const u8, qbuf.as_mut_ptr().add(in_hdr), std::mem::size_of::<STORAGE_PROTOCOL_SPECIFIC_DATA>());
        let mut out = vec![0u8; outsz];
        let mut ret = 0u32;
        let ok = DeviceIoControl(h, 0x2D1400, Some(qbuf.as_ptr() as *const _), q_sz as u32, Some(out.as_mut_ptr() as *mut _), out.len() as u32, Some(&mut ret), None);
        if ok.is_err() {
            println!("-- NVMe health [{label}]: {}", result(ok));
            return;
        }
        let d = &*(out.as_ptr() as *const STORAGE_PROTOCOL_DATA_DESCRIPTOR);
        let o = d.ProtocolSpecificData.ProtocolDataOffset as usize;
        let l = d.ProtocolSpecificData.ProtocolDataLength as usize;
        println!("-- NVMe health [{label}]: OK ret={ret} off={o} len={l}");
        if l > 0 && o + l.min(128) <= out.len() {
            hex(&out[o..o + l.min(128)]);
        }
    }

    /// IOCTL_STORAGE_PROTOCOL_COMMAND: NVMe Admin Get Log Page 0x02 (SMART/health).
    /// layout=0: поля по windows-крейту (Command на 80); layout=1: как в SDK с CommandType (Command на 84).
    unsafe fn proto_cmd(h: HANDLE, layout: usize) {
        let mut buf = vec![0u8; 128 + 512];
        let (cmd_off, base) = if layout == 0 { (80usize, 0usize) } else { (84, 4) };
        let mut put = |o: usize, v: u32| buf[o..o + 4].copy_from_slice(&v.to_le_bytes());
        put(0, 1); // Version = STORAGE_PROTOCOL_STRUCTURE_VERSION
        put(4, 80); // Length
        put(8, 3); // ProtocolTypeNvme
        put(12 + base, 0); // Flags
        put(24 + base, 64); // CommandLength
        put(36 + base, 512); // DataFromDeviceTransferLength
        put(40 + base, 10); // TimeOutValue
        put(52 + base, cmd_off as u32 + 64); // DataFromDeviceBufferOffset
        put(cmd_off, 0x00000102); // opcode GET LOG PAGE, flags 0, CID 1
        put(cmd_off + 4, 0xFFFFFFFF); // NSID
        put(cmd_off + 24, 127); // dw10: NUMDL = 512/4 - 1
        let total = cmd_off + 64 + 512;
        let mut ret = 0u32;
        let ok = DeviceIoControl(h, 3003328, Some(buf.as_ptr() as *const _), total as u32, Some(buf.as_mut_ptr() as *mut _), total as u32, Some(&mut ret), None);
        if ok.is_err() {
            println!("-- PROTOCOL_COMMAND layout={layout}: {}", result(ok));
            return;
        }
        let g = |o: usize| u32::from_le_bytes([buf[o], buf[o + 1], buf[o + 2], buf[o + 3]]);
        println!("-- PROTOCOL_COMMAND layout={layout}: OK ret={ret} ReturnStatus={} ErrorCode={}", g(16 + base), g(20 + base));
        hex(&buf[cmd_off + 64..cmd_off + 64 + 128]);
    }

    /// IOCTL_ATA_PASS_THROUGH — SMART READ DATA (0xB0 / features 0xD0).
    #[allow(dead_code)]
    unsafe fn ata_pass(h: HANDLE, cmd: u8, feat: u8, lba_mid: u8, lba_hi: u8, dev: u8) {
        let mut buf = [0u8; 48 + 512];
        buf[0] = 48; // Length
        buf[2] = 0x02 | 0x20; // ATA_DATA_IN | ATA_DRIVES_LBA_MODE
        buf[3] = 0; // DataTransferLength = 512 (LE): 0x200
        buf[4] = 2;
        buf[11] = 5; // TimeOutValue
        let t = &mut buf[40..48];
        t[0] = feat;
        t[1] = 1;
        t[2] = 1;
        t[3] = lba_mid;
        t[4] = lba_hi;
        t[5] = dev;
        t[6] = cmd;
        let mut ret = 0u32;
        let ok = DeviceIoControl(h, 0x4D02C, Some(buf.as_ptr() as *const _), 48, Some(buf.as_mut_ptr() as *mut _), buf.len() as u32, Some(&mut ret), None);
        if ok.is_err() {
            println!("-- ATA_PASS cmd={cmd:02X}: {}", result(ok));
            return;
        }
        println!("-- ATA_PASS cmd={cmd:02X}: OK ret={ret}");
        if cmd == 0xB0 {
            dump_attrs(&buf[48..]);
        } else {
            hex(&buf[48..48 + 64]);
        }
    }

    #[derive(Deserialize)]
    struct PredictData {
        InstanceName: String,
        VendorSpecific: Vec<u8>,
    }
    #[derive(Deserialize)]
    struct PredictStatus {
        InstanceName: String,
        PredictFailure: bool,
        Reason: i64,
    }
    #[derive(Deserialize)]
    struct Drive {
        Index: u32,
        Model: String,
        PNPDeviceID: String,
        Size: u64,
    }

    pub fn main() {
        let com = wmi::COMLibrary::new().unwrap();
        let wmi = wmi::WMIConnection::new(com).unwrap();
        let drives: Vec<Drive> = wmi.raw_query("SELECT Index, Model, PNPDeviceID, Size FROM Win32_DiskDrive").unwrap();
        let mut max = 0u32;
        for d in &drives {
            println!("DRIVE {} {} {} pnp={}", d.Index, d.Model, d.Size, d.PNPDeviceID);
            max = max.max(d.Index);
        }
        // варианты прав на дескриптор: FILE_READ_ATTRIBUTES / 0 / GENERIC_READ / GENERIC_RW
        for n in 0..=max {
            let h = open_acc(n, std::env::var("DW_PROBE_ACCESS").ok().and_then(|v| v.parse().ok()).unwrap_or(0xC000_0000));
            println!("\n=========== PD{n} access=GENERIC_RW");
            let h = match h {
                Ok(h) => h,
                Err(e) => {
                    println!("   open: {e}");
                    continue;
                }
            };
            unsafe {
                temperature(h);
                predict(h);
                // (label, sub4, len, in_hdr, dtype, outsz); dtype: 1 = identify, 2 = log page
                for v in [
                    ("hdr8 off40 len512", 0u32, 512u32, 8usize, 2u32, 560usize, 40u32),
                    ("hdr8 off0 len512", 0, 512, 8, 2, 560, 0),
                    ("hdr8 identify len4096", 1, 4096, 8, 1, 4144, 40),
                ] {
                    nvme(h, v.0, v.1, v.2, v.3, v.4, v.5, v.6);
                }
                proto_cmd(h, 0);
                proto_cmd(h, 1);
                let _ = CloseHandle(h);
            }
        }

        println!("\n===================== WMI root\\wmi");
        let w = wmi::WMIConnection::with_namespace_path(r"ROOT\WMI", wmi::COMLibrary::new().unwrap()).unwrap();
        match w.raw_query::<PredictData>("SELECT InstanceName, VendorSpecific FROM MSStorageDriver_FailurePredictData") {
            Ok(rows) => {
                let th: Vec<PredictData> = w.raw_query("SELECT InstanceName, VendorSpecific FROM MSStorageDriver_FailurePredictThresholds").unwrap_or_default();
                for r in rows {
                    println!("--- {}", r.InstanceName);
                    hex(&r.VendorSpecific[..r.VendorSpecific.len().min(362)]);
                    dump_attrs(&r.VendorSpecific);
                    for t in &th {
                        if t.InstanceName == r.InstanceName {
                            let mut line = String::from("  thresholds:");
                            for i in 0..30 {
                                let o = 2 + i * 12;
                                if o + 12 <= t.VendorSpecific.len() && t.VendorSpecific[o] != 0 {
                                    line.push_str(&format!(" {}:{}", t.VendorSpecific[o], t.VendorSpecific[o + 1]));
                                }
                            }
                            println!("{line}");
                        }
                    }
                }
            }
            Err(e) => println!("   err: {e}"),
        }
        match w.raw_query::<PredictStatus>("SELECT InstanceName, PredictFailure, Reason FROM MSStorageDriver_FailurePredictStatus") {
            Ok(rows) => for r in rows { println!("   status {} fail={} reason={}", r.InstanceName, r.PredictFailure, r.Reason); },
            Err(e) => println!("   err: {e}"),
        }
    }

}
