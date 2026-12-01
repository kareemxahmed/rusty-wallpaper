// Shared by rusty_engine/build.rs and rusty_gui/build.rs (via include!).
// Turns assets/rusty-wallpaper.ico into a Windows .res file with no extra tools or crates,
// then links it into the exe. Works with the MSVC and GNU Windows targets.
// Does nothing when the target is not Windows.

fn res_record(out: &mut Vec<u8>, rtype: u16, name: u16, data: &[u8]) {
    out.extend_from_slice(&(data.len() as u32).to_le_bytes()); // DataSize
    out.extend_from_slice(&32u32.to_le_bytes()); // HeaderSize
    out.extend_from_slice(&[0xFF, 0xFF]);
    out.extend_from_slice(&rtype.to_le_bytes());
    out.extend_from_slice(&[0xFF, 0xFF]);
    out.extend_from_slice(&name.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes()); // DataVersion
    out.extend_from_slice(&0x1030u16.to_le_bytes()); // MemoryFlags
    out.extend_from_slice(&0x0409u16.to_le_bytes()); // Language en-US
    out.extend_from_slice(&0u32.to_le_bytes()); // Version
    out.extend_from_slice(&0u32.to_le_bytes()); // Characteristics
    out.extend_from_slice(data);
    while out.len() % 4 != 0 {
        out.push(0);
    }
}

fn embed_app_icon(ico_path: &str) {
    if std::env::var("CARGO_CFG_TARGET_OS").map(|v| v != "windows").unwrap_or(true) {
        return;
    }
    println!("cargo:rerun-if-changed={ico_path}");
    let ico = std::fs::read(ico_path).expect("cannot read the .ico file");
    let count = u16::from_le_bytes([ico[4], ico[5]]) as usize;
    let mut res: Vec<u8> = Vec::new();
    // Empty first record every .res file starts with.
    res.extend_from_slice(&0u32.to_le_bytes());
    res.extend_from_slice(&32u32.to_le_bytes());
    res.extend_from_slice(&[0xFF, 0xFF, 0, 0, 0xFF, 0xFF, 0, 0]);
    res.extend_from_slice(&[0u8; 16]);
    let mut group: Vec<u8> = vec![0, 0, 1, 0];
    group.extend_from_slice(&(count as u16).to_le_bytes());
    for i in 0..count {
        let e = &ico[6 + i * 16..6 + (i + 1) * 16];
        let size = u32::from_le_bytes([e[8], e[9], e[10], e[11]]) as usize;
        let off = u32::from_le_bytes([e[12], e[13], e[14], e[15]]) as usize;
        res_record(&mut res, 3, (i + 1) as u16, &ico[off..off + size]); // RT_ICON
        group.extend_from_slice(&e[..12]);
        group.extend_from_slice(&((i + 1) as u16).to_le_bytes());
    }
    res_record(&mut res, 14, 1, &group); // RT_GROUP_ICON, id 1
    let out = std::path::PathBuf::from(std::env::var("OUT_DIR").unwrap()).join("app_icon.res");
    std::fs::write(&out, res).unwrap();
    println!("cargo:rustc-link-arg-bins={}", out.display());
}
