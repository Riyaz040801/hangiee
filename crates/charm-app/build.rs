//! Embeds the Hangiee application `.ico` resource into `charm-app.exe` on Windows.

use std::env;
use std::fs;
use std::path::{Path, PathBuf};

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    let target_os = env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    if target_os != "windows" {
        return;
    }

    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let ico_path = manifest_dir.join("../../assets/logo/hangiee-logo.ico");
    println!("cargo:rerun-if-changed={}", ico_path.display());

    let Ok(ico_bytes) = fs::read(&ico_path) else {
        println!(
            "cargo:warning=missing Windows icon asset at {}",
            ico_path.display()
        );
        return;
    };

    let out_dir = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR"));
    let target_env = env::var("CARGO_CFG_TARGET_ENV").unwrap_or_default();

    if target_env == "msvc" {
        let res_bytes = build_win32_res_from_ico(&ico_bytes)
            .expect("valid ICO file for Windows .res generation");
        let res_path = out_dir.join("hangiee-icon.res");
        fs::write(&res_path, res_bytes).expect("failed to write hangiee-icon.res");
        println!("cargo:rustc-link-arg-bin=charm-app={}", res_path.display());
    } else if let Some(rc_path) = write_rc_file(&out_dir, &ico_path) {
        let obj_path = out_dir.join("hangiee-icon.o");
        if std::process::Command::new("windres")
            .arg(&rc_path)
            .arg("-O")
            .arg("coff")
            .arg("-o")
            .arg(&obj_path)
            .status()
            .is_ok_and(|s| s.success())
        {
            println!("cargo:rustc-link-arg-bin=charm-app={}", obj_path.display());
        }
    }
}

fn write_rc_file(out_dir: &Path, ico_path: &Path) -> Option<PathBuf> {
    let rc_path = out_dir.join("hangiee-icon.rc");
    let escaped = ico_path.to_string_lossy().replace('\\', "\\\\");
    let content = format!("1 ICON \"{escaped}\"\n");
    fs::write(&rc_path, content).ok()?;
    Some(rc_path)
}

fn read_u16_le(bytes: &[u8], off: usize) -> Result<u16, String> {
    let slice = bytes
        .get(off..off + 2)
        .ok_or_else(|| "unexpected EOF reading u16".to_string())?;
    Ok(u16::from_le_bytes([slice[0], slice[1]]))
}

fn read_u32_le(bytes: &[u8], off: usize) -> Result<u32, String> {
    let slice = bytes
        .get(off..off + 4)
        .ok_or_else(|| "unexpected EOF reading u32".to_string())?;
    Ok(u32::from_le_bytes([slice[0], slice[1], slice[2], slice[3]]))
}

fn push_res_record(out: &mut Vec<u8>, res_type: u16, res_name: u16, data: &[u8]) {
    let data_size = data.len() as u32;
    let header_size = 32u32;

    out.extend_from_slice(&data_size.to_le_bytes());
    out.extend_from_slice(&header_size.to_le_bytes());
    out.extend_from_slice(&0xFFFFu16.to_le_bytes());
    out.extend_from_slice(&res_type.to_le_bytes());
    out.extend_from_slice(&0xFFFFu16.to_le_bytes());
    out.extend_from_slice(&res_name.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes()); // DataVersion
    out.extend_from_slice(&0x1030u16.to_le_bytes()); // MemoryFlags: MOVEABLE | PURE | DISCARDABLE
    out.extend_from_slice(&0u16.to_le_bytes()); // LanguageId: neutral
    out.extend_from_slice(&0u32.to_le_bytes()); // Version
    out.extend_from_slice(&0u32.to_le_bytes()); // Characteristics

    out.extend_from_slice(data);
    while !out.len().is_multiple_of(4) {
        out.push(0);
    }
}

/// Converts a standard Windows `.ico` file into a binary Win32 `.res` resource containing
/// `RT_ICON` (3) and `RT_GROUP_ICON` (14) records so MSVC `link.exe` embeds the app icon.
fn build_win32_res_from_ico(ico: &[u8]) -> Result<Vec<u8>, String> {
    if read_u16_le(ico, 0)? != 0 || read_u16_le(ico, 2)? != 1 {
        return Err("not a valid ICO header".to_string());
    }
    let count = read_u16_le(ico, 4)?;
    if count == 0 {
        return Err("ICO contains zero images".to_string());
    }

    let mut out = Vec::with_capacity(ico.len() + 256);
    // Win32 `.res` 32-byte null header record.
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&32u32.to_le_bytes());
    out.extend_from_slice(&0xFFFFu16.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&0xFFFFu16.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());

    let mut group_dir = Vec::with_capacity(6 + usize::from(count) * 14);
    group_dir.extend_from_slice(&0u16.to_le_bytes()); // idReserved
    group_dir.extend_from_slice(&1u16.to_le_bytes()); // idType = 1 (ICO)
    group_dir.extend_from_slice(&count.to_le_bytes()); // idCount

    const RT_ICON: u16 = 3;
    const RT_GROUP_ICON: u16 = 14;

    for i in 0..count {
        let entry_off = 6 + usize::from(i) * 16;
        let width = *ico.get(entry_off).ok_or("missing width")?;
        let height = *ico.get(entry_off + 1).ok_or("missing height")?;
        let color_count = *ico.get(entry_off + 2).ok_or("missing color count")?;
        let reserved = *ico.get(entry_off + 3).ok_or("missing reserved")?;
        let planes = read_u16_le(ico, entry_off + 4)?;
        let bit_count = read_u16_le(ico, entry_off + 6)?;
        let bytes_in_res = read_u32_le(ico, entry_off + 8)?;
        let img_offset = read_u32_le(ico, entry_off + 12)? as usize;

        let img_end = img_offset
            .checked_add(bytes_in_res as usize)
            .ok_or("icon image offset overflow")?;
        let img_data = ico
            .get(img_offset..img_end)
            .ok_or("icon image slice out of bounds")?;

        let icon_id = i + 1;
        push_res_record(&mut out, RT_ICON, icon_id, img_data);

        group_dir.push(width);
        group_dir.push(height);
        group_dir.push(color_count);
        group_dir.push(reserved);
        group_dir.extend_from_slice(&planes.to_le_bytes());
        group_dir.extend_from_slice(&bit_count.to_le_bytes());
        group_dir.extend_from_slice(&bytes_in_res.to_le_bytes());
        group_dir.extend_from_slice(&icon_id.to_le_bytes());
    }

    push_res_record(&mut out, RT_GROUP_ICON, 1, &group_dir);
    Ok(out)
}
