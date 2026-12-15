use std::{env, fs, io, path::PathBuf};

// Both MSVC and LLD accept .res files. Encode ordinal resource headers directly
// so cross builds don't require the Windows SDK resource compiler.
fn resource(out: &mut Vec<u8>, kind: u16, id: u16, bytes: &[u8]) {
    let ordinal = |value: u16| (u32::from(value) << 16) | 0xffff;
    for field in [
        bytes.len() as u32,
        32,
        ordinal(kind),
        ordinal(id),
        0,
        0,
        0,
        0,
    ] {
        out.extend(field.to_le_bytes());
    }
    out.extend(bytes);
    out.resize(out.len().next_multiple_of(4), 0);
}

fn main() -> io::Result<()> {
    println!("cargo:rerun-if-changed=TypeClaw.ico");
    if env::var_os("CARGO_CFG_WINDOWS").is_none() {
        return Ok(());
    }
    let icon = fs::read("TypeClaw.ico")?;
    let count = u16::from_le_bytes([icon[4], icon[5]]);
    let mut group = icon[..6].to_vec();
    let mut out = Vec::new();
    resource(&mut out, 0, 0, &[]);
    // RT_GROUP_ICON replaces each ICO file offset with a 16-bit RT_ICON ID.
    for id in 1..=count {
        let pos = 6 + usize::from(id - 1) * 16;
        let entry = &icon[pos..pos + 16];
        let size = u32::from_le_bytes(entry[8..12].try_into().map_err(io::Error::other)?) as usize;
        let offset = u32::from_le_bytes(entry[12..].try_into().map_err(io::Error::other)?) as usize;
        resource(&mut out, 3, id, &icon[offset..offset + size]);
        group.extend(&entry[..12]);
        group.extend(id.to_le_bytes());
    }
    resource(&mut out, 14, 1, &group);
    let path =
        PathBuf::from(env::var_os("OUT_DIR").ok_or(io::ErrorKind::NotFound)?).join("TypeClaw.res");
    fs::write(&path, out)?;
    println!("cargo:rustc-link-arg={}", path.display());
    Ok(())
}
