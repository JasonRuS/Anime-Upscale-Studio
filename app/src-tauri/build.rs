use std::env;
use std::fs;
use std::path::PathBuf;

const APP_MANIFEST_XML: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<assembly xmlns="urn:schemas-microsoft-com:asm.v1" manifestVersion="1.0" xmlns:asmv3="urn:schemas-microsoft-com:asm.v3">
  <dependency>
    <dependentAssembly>
      <assemblyIdentity type="win32" name="Microsoft.Windows.Common-Controls" version="6.0.0.0" processorArchitecture="*" publicKeyToken="6595b64144ccf1df" language="*" />
    </dependentAssembly>
  </dependency>
  <asmv3:application>
    <asmv3:windowsSettings>
      <dpiAware xmlns="http://schemas.microsoft.com/SMI/2005/WindowsSettings">true/pm</dpiAware>
      <dpiAwareness xmlns="http://schemas.microsoft.com/SMI/2016/WindowsSettings">PerMonitorV2,PerMonitor</dpiAwareness>
    </asmv3:windowsSettings>
  </asmv3:application>
  <trustInfo xmlns="urn:schemas-microsoft-com:asm.v3">
    <security>
      <requestedPrivileges>
        <requestedExecutionLevel level="asInvoker" uiAccess="false" />
      </requestedPrivileges>
    </security>
  </trustInfo>
</assembly>"#;

fn push_dir_header(buf: &mut Vec<u8>, id_count: u16) {
    buf.extend_from_slice(&0u32.to_le_bytes()); // Characteristics
    buf.extend_from_slice(&0u32.to_le_bytes()); // TimeDateStamp
    buf.extend_from_slice(&0u16.to_le_bytes()); // MajorVersion
    buf.extend_from_slice(&0u16.to_le_bytes()); // MinorVersion
    buf.extend_from_slice(&0u16.to_le_bytes()); // NumberOfNamedEntries
    buf.extend_from_slice(&id_count.to_le_bytes());
}

fn push_dir_entry(buf: &mut Vec<u8>, id: u32, offset: u32, is_subdir: bool) {
    buf.extend_from_slice(&id.to_le_bytes());
    let val = if is_subdir { 0x8000_0000 | offset } else { offset };
    buf.extend_from_slice(&val.to_le_bytes());
}

fn utf16z(text: &str) -> Vec<u8> {
    text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect()
}

fn version_block(key: &str, value: &[u8], value_len: u16, text: bool, children: &[Vec<u8>]) -> Vec<u8> {
    let mut block = vec![0; 6];
    block.extend(utf16z(key));
    block.resize(block.len().next_multiple_of(4), 0);
    block.extend(value);
    for child in children {
        block.resize(block.len().next_multiple_of(4), 0);
        block.extend(child);
    }
    let len = (block.len() as u16).to_le_bytes();
    block[0..2].copy_from_slice(&len);
    block[2..4].copy_from_slice(&value_len.to_le_bytes());
    block[4..6].copy_from_slice(&u16::from(text).to_le_bytes());
    block
}

fn version_resource() -> Vec<u8> {
    let version = env!("CARGO_PKG_VERSION");
    let major: u32 = env!("CARGO_PKG_VERSION_MAJOR").parse().expect("numeric major version");
    let minor: u32 = env!("CARGO_PKG_VERSION_MINOR").parse().expect("numeric minor version");
    let patch: u32 = env!("CARGO_PKG_VERSION_PATCH").parse().expect("numeric patch version");
    let high = (major << 16) | minor;
    let low = patch << 16;
    let fixed: Vec<u8> = [
        0xFEEF04BDu32, 0x0001_0000, high, low, high, low, 0x3f, 0, 0x0004_0004, 1, 0, 0, 0,
    ].into_iter().flat_map(u32::to_le_bytes).collect();
    let string = |key: &str, value: &str| {
        let value = utf16z(value);
        version_block(key, &value, (value.len() / 2) as u16, true, &[])
    };
    let table = version_block("040904B0", &[], 0, true, &[
        string("FileDescription", "Anime Upscale Studio"),
        string("FileVersion", version),
        string("ProductName", "Anime Upscale Studio"),
        string("ProductVersion", version),
    ]);
    let strings = version_block("StringFileInfo", &[], 0, true, &[table]);
    let translation = version_block("Translation", &[0x09, 0x04, 0xB0, 0x04], 4, false, &[]);
    let variables = version_block("VarFileInfo", &[], 0, true, &[translation]);
    version_block("VS_VERSION_INFO", &fixed, fixed.len() as u16, false, &[strings, variables])
}

/// Build an x86_64 COFF `.rsrc` object with the icon, version and DPI manifest,
/// avoiding broken MinGW `windres` shims or non-ASCII path encoding issues on Windows GNU toolchains.
fn build_coff_rsrc_x64(ico: &[u8]) -> Result<Vec<u8>, String> {
    if ico.len() < 6 || u16::from_le_bytes([ico[2], ico[3]]) != 1 {
        return Err("invalid ICO header".into());
    }
    let count = u16::from_le_bytes([ico[4], ico[5]]) as usize;
    if count == 0 || ico.len() < 6 + count * 16 {
        return Err("truncated ICO directory".into());
    }

    let mut frames: Vec<&[u8]> = Vec::with_capacity(count);
    let mut grp_dir = Vec::with_capacity(6 + count * 14);
    grp_dir.extend_from_slice(&0u16.to_le_bytes());
    grp_dir.extend_from_slice(&1u16.to_le_bytes());
    grp_dir.extend_from_slice(&(count as u16).to_le_bytes());

    for i in 0..count {
        let entry = &ico[6 + i * 16..6 + (i + 1) * 16];
        let size = u32::from_le_bytes([entry[8], entry[9], entry[10], entry[11]]) as usize;
        let offset = u32::from_le_bytes([entry[12], entry[13], entry[14], entry[15]]) as usize;
        if offset.saturating_add(size) > ico.len() {
            return Err(format!("ICO frame {i} out of bounds"));
        }
        frames.push(&ico[offset..offset + size]);
        grp_dir.extend_from_slice(&entry[0..12]);
        grp_dir.extend_from_slice(&((i + 1) as u16).to_le_bytes());
    }

    // Leaf payloads in sorted (Type, ID) order:
    //   0..count : RT_ICON (Type 3), IDs 1..=count
    //   count    : RT_GROUP_ICON (Type 14), ID 1 (primary Explorer icon)
    //   count+1  : RT_GROUP_ICON (Type 14), ID 32512 (IDI_APPLICATION)
    //   count+2  : RT_VERSION (Type 16), ID 1
    //   count+3  : RT_MANIFEST (Type 24), ID 1
    let version_info = version_resource();
    let mut payloads: Vec<&[u8]> = Vec::with_capacity(count + 4);
    for f in &frames {
        payloads.push(f);
    }
    payloads.push(&grp_dir);
    payloads.push(&grp_dir);
    payloads.push(&version_info);
    payloads.push(APP_MANIFEST_XML.as_bytes());

    let m = payloads.len();
    let off_type3 = 48usize;
    let off_type14 = off_type3 + 16 + count * 8;
    let off_type16 = off_type14 + 16 + 2 * 8;
    let off_type24 = off_type16 + 16 + 8;
    let off_lang_base = off_type24 + 16 + 8;
    let off_data_entries = off_lang_base + m * 24;

    let mut rsrc = Vec::with_capacity(off_data_entries + m * 16 + ico.len() + 2048);

    // Level 1: Root resource directory (Types 3, 14, 16, 24)
    push_dir_header(&mut rsrc, 4);
    push_dir_entry(&mut rsrc, 3, off_type3 as u32, true);
    push_dir_entry(&mut rsrc, 14, off_type14 as u32, true);
    push_dir_entry(&mut rsrc, 16, off_type16 as u32, true);
    push_dir_entry(&mut rsrc, 24, off_type24 as u32, true);

    // Level 2: Type 3 (RT_ICON) IDs 1..=count
    push_dir_header(&mut rsrc, count as u16);
    for i in 0..count {
        let lang_off = off_lang_base + i * 24;
        push_dir_entry(&mut rsrc, (i + 1) as u32, lang_off as u32, true);
    }

    // Level 2: Type 14 (RT_GROUP_ICON) IDs 1 and 32512
    push_dir_header(&mut rsrc, 2);
    push_dir_entry(&mut rsrc, 1, (off_lang_base + count * 24) as u32, true);
    push_dir_entry(&mut rsrc, 32512, (off_lang_base + (count + 1) * 24) as u32, true);

    // Level 2: Type 16 (RT_VERSION) ID 1
    push_dir_header(&mut rsrc, 1);
    push_dir_entry(&mut rsrc, 1, (off_lang_base + (count + 2) * 24) as u32, true);

    // Level 2: Type 24 (RT_MANIFEST) ID 1
    push_dir_header(&mut rsrc, 1);
    push_dir_entry(&mut rsrc, 1, (off_lang_base + (count + 3) * 24) as u32, true);

    // Level 3: Language directories (0x0409 en-US)
    for k in 0..m {
        let de_off = off_data_entries + k * 16;
        push_dir_header(&mut rsrc, 1);
        push_dir_entry(&mut rsrc, 0x0409, de_off as u32, false);
    }
    assert_eq!(rsrc.len(), off_data_entries);

    // Reserve IMAGE_RESOURCE_DATA_ENTRY slots
    rsrc.resize(off_data_entries + m * 16, 0);

    let mut reloc_offsets: Vec<u32> = Vec::with_capacity(m);
    for (k, payload) in payloads.iter().enumerate() {
        while rsrc.len() % 8 != 0 {
            rsrc.push(0);
        }
        let data_off = rsrc.len() as u32;
        let data_len = payload.len() as u32;
        let de_off = off_data_entries + k * 16;
        rsrc[de_off..de_off + 4].copy_from_slice(&data_off.to_le_bytes());
        rsrc[de_off + 4..de_off + 8].copy_from_slice(&data_len.to_le_bytes());
        reloc_offsets.push(de_off as u32);
        rsrc.extend_from_slice(payload);
    }
    while rsrc.len() % 4 != 0 {
        rsrc.push(0);
    }

    let raw_ptr = 60u32; // 20-byte COFF header + 40-byte section header
    let reloc_ptr = raw_ptr + rsrc.len() as u32;
    let symtab_ptr = reloc_ptr + (m as u32) * 10;

    let mut coff = Vec::with_capacity(symtab_ptr as usize + 22);
    // IMAGE_FILE_HEADER (20 bytes)
    coff.extend_from_slice(&0x8664u16.to_le_bytes()); // IMAGE_FILE_MACHINE_AMD64
    coff.extend_from_slice(&1u16.to_le_bytes()); // NumberOfSections
    coff.extend_from_slice(&0u32.to_le_bytes()); // TimeDateStamp
    coff.extend_from_slice(&symtab_ptr.to_le_bytes());
    coff.extend_from_slice(&1u32.to_le_bytes()); // NumberOfSymbols
    coff.extend_from_slice(&0u16.to_le_bytes()); // SizeOfOptionalHeader
    coff.extend_from_slice(&0u16.to_le_bytes()); // Characteristics

    // IMAGE_SECTION_HEADER for `.rsrc` (40 bytes)
    coff.extend_from_slice(b".rsrc\0\0\0");
    coff.extend_from_slice(&0u32.to_le_bytes()); // VirtualSize
    coff.extend_from_slice(&0u32.to_le_bytes()); // VirtualAddress
    coff.extend_from_slice(&(rsrc.len() as u32).to_le_bytes()); // SizeOfRawData
    coff.extend_from_slice(&raw_ptr.to_le_bytes());
    coff.extend_from_slice(&reloc_ptr.to_le_bytes());
    coff.extend_from_slice(&0u32.to_le_bytes()); // PointerToLinenumbers
    coff.extend_from_slice(&(m as u16).to_le_bytes()); // NumberOfRelocations
    coff.extend_from_slice(&0u16.to_le_bytes()); // NumberOfLinenumbers
    coff.extend_from_slice(&0x4030_0040u32.to_le_bytes()); // INITIALIZED_DATA | ALIGN_4BYTES | MEM_READ

    // Section raw data
    coff.extend_from_slice(&rsrc);

    // Relocations (IMAGE_REL_AMD64_ADDR32NB = 0x0003 against symbol 0 `.rsrc`)
    for rva_off in reloc_offsets {
        coff.extend_from_slice(&rva_off.to_le_bytes());
        coff.extend_from_slice(&0u32.to_le_bytes());
        coff.extend_from_slice(&0x0003u16.to_le_bytes());
    }

    // Symbol 0: `.rsrc` (18 bytes)
    coff.extend_from_slice(b".rsrc\0\0\0");
    coff.extend_from_slice(&0u32.to_le_bytes()); // Value
    coff.extend_from_slice(&1i16.to_le_bytes()); // SectionNumber = 1
    coff.extend_from_slice(&0u16.to_le_bytes()); // Type
    coff.push(3); // IMAGE_SYM_CLASS_STATIC
    coff.push(0); // NumberOfAuxSymbols

    // Empty COFF string table (4 bytes)
    coff.extend_from_slice(&4u32.to_le_bytes());

    Ok(coff)
}

fn main() {
    println!("cargo:rerun-if-changed=icons/icon.ico");
    tauri_build::build();

    let is_windows = env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows");
    let is_x64 = env::var("CARGO_CFG_TARGET_ARCH").as_deref() == Ok("x86_64");
    let is_gnu = env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("gnu");

    if is_windows && is_x64 && is_gnu {
        if let (Ok(manifest_dir), Ok(out_dir)) = (env::var("CARGO_MANIFEST_DIR"), env::var("OUT_DIR")) {
            let ico_path = PathBuf::from(&manifest_dir).join("icons").join("icon.ico");
            let libres_path = PathBuf::from(&out_dir).join("libresource.a");
            let needs_patch = match fs::metadata(&libres_path) {
                Ok(meta) => meta.len() < 8192,
                Err(_) => true,
            };
            if needs_patch && ico_path.is_file() {
                let ico_bytes = fs::read(&ico_path).expect("failed to read icons/icon.ico");
                let coff = build_coff_rsrc_x64(&ico_bytes).expect("failed to build COFF .rsrc icon");
                let had_libres = libres_path.exists();
                fs::write(&libres_path, &coff).expect("failed to write COFF .rsrc object");
                if !had_libres {
                    println!("cargo:rustc-link-arg-bins={}", libres_path.display());
                }
            }
        }
    }
}
