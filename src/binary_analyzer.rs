//! Static size analysis of ELF / PE / Mach-O binaries via goblin.

use std::fs;
use std::path::Path;

use anyhow::{anyhow, Context, Result};
use goblin::Object;

use crate::fmt::{human, percent};
use crate::model::{BinaryReport, Finding, SectionInfo, Severity};

const CATEGORY_ORDER: [&str; 10] = [
    "code", "rodata", "data", "unwind", "linkage", "symbols", "debug", "resources", "notes", "other",
];

pub fn analyze_file(path: &Path) -> Result<BinaryReport> {
    let bytes = fs::read(path).with_context(|| format!("cannot read {}", path.display()))?;
    analyze_bytes(&path.display().to_string(), bytes)
}

pub fn analyze_bytes(path: &str, bytes: Vec<u8>) -> Result<BinaryReport> {
    let file_size = bytes.len() as u64;
    let obj = Object::parse(&bytes).map_err(|e| anyhow!("unrecognized binary format: {e}"))?;

    match obj {
        Object::Elf(elf) => analyze_elf(path, &bytes, file_size, &elf),
        Object::PE(pe) => analyze_pe(path, &bytes, file_size, &pe),
        Object::Mach(mach) => {
            // `Object::Mach` is either a single Mach-O image or a fat multi-arch container.
            // Fat binaries need slice selection, which is out of scope for now.
            let macho = match mach {
                goblin::mach::Mach::Binary(m) => m,
                goblin::mach::Mach::Fat(_) => {
                    return Err(anyhow!(
                        "fat (multi-architecture) Mach-O is not supported yet — extract one slice first (lipo -thin <arch>)"
                    ));
                }
            };
            // Deliberately minimal: goblin's Mach-O segment/section iterator API is unstable
            // across releases; libs, arch and entry are stable fields.
            let arch = match macho.header.cputype {
                0x0100_0007 => "x86_64",
                7 => "x86",
                0x0100_000c => "aarch64",
                12 => "arm",
                _ => "unknown",
            }
            .to_string();
            let bits = if macho.is_64 { 64 } else { 32 };
            let libraries: Vec<String> = macho.libs.iter().map(|s| s.to_string()).collect();
            let runtime = detect_runtime(&bytes, &[]);
            let notes = vec![
                "Mach-O section breakdown is not implemented yet — showing format, entry and linked libraries only."
                    .to_string(),
            ];
            let entry = macho.entry;
            Ok(finish(
                path,
                file_size,
                "Mach-O",
                arch,
                bits,
                "Mach-O image".to_string(),
                entry,
                None,
                None,
                Vec::new(),
                libraries,
                runtime,
                notes,
            ))
        }
        Object::Archive(_) => Ok(archive_report(path, file_size)),
        _ => Err(anyhow!(
            "unsupported object format (not ELF, PE, Mach-O or ar archive)"
        )),
    }
}

fn archive_report(path: &str, file_size: u64) -> BinaryReport {
    BinaryReport {
        path: path.to_string(),
        file_size,
        format: "ar archive".to_string(),
        arch: "-".to_string(),
        bits: 0,
        kind: "static library / relocatable archive".to_string(),
        entry: 0,
        interpreter: None,
        soname: None,
        runtime: "n/a".to_string(),
        sections: Vec::new(),
        categories: Vec::new(),
        unaccounted: 0,
        libraries: Vec::new(),
        findings: Vec::new(),
        notes: vec![
            "This is a static archive (.a / .rlib). It is link-time material — analyze the final linked binary instead."
                .to_string(),
        ],
    }
}

fn analyze_elf(
    path: &str,
    bytes: &[u8],
    file_size: u64,
    elf: &goblin::elf::Elf<'_>,
) -> Result<BinaryReport> {
    let mut sections = Vec::new();
    let mut bss: u64 = 0;

    for sh in &elf.section_headers {
        let name = elf.shdr_strtab.get_at(sh.sh_name).unwrap_or("").to_string();
        // SHT_NOBITS (8): zero-filled at load time, occupies no file space.
        if sh.sh_type == 8 {
            bss = bss.saturating_add(sh.sh_size);
            continue;
        }
        if sh.sh_size == 0 {
            continue;
        }
        let category = classify_elf(&name);
        sections.push(SectionInfo {
            name,
            size: sh.sh_size,
            category,
        });
    }

    let arch = match elf.header.e_machine {
        3 => "x86",
        62 => "x86_64",
        183 => "aarch64",
        40 => "arm",
        243 => "riscv",
        20 => "ppc",
        21 => "ppc64",
        22 => "s390x",
        8 => "mips",
        2 => "sparc",
        _ => "unknown",
    }
    .to_string();
    let bits = if elf.is_64 { 64 } else { 32 };
    let kind = if elf.interpreter.is_some() {
        "executable"
    } else if elf.is_lib {
        "shared library"
    } else if elf.header.e_type == 1 {
        "relocatable object"
    } else {
        "executable"
    }
    .to_string();

    let runtime = detect_runtime(bytes, &sections);
    let libraries: Vec<String> = elf.libraries.iter().map(|s| s.to_string()).collect();
    let mut notes = Vec::new();
    if bss >= 256 * 1024 {
        notes.push(format!(
            ".bss: {} of zero-filled data — virtual only, 0 bytes on disk.",
            human(bss)
        ));
    }

    Ok(finish(
        path,
        file_size,
        "ELF",
        arch,
        bits,
        kind,
        elf.entry,
        elf.interpreter.map(|s| s.to_string()),
        elf.soname.map(|s| s.to_string()),
        sections,
        libraries,
        runtime,
        notes,
    ))
}

fn analyze_pe(
    path: &str,
    bytes: &[u8],
    file_size: u64,
    pe: &goblin::pe::PE<'_>,
) -> Result<BinaryReport> {
    let mut sections = Vec::new();
    for s in &pe.sections {
        let raw_name = s
            .real_name
            .clone()
            .unwrap_or_else(|| cstr8(&s.name));
        let name = raw_name.trim_matches('\0').to_string();
        let size = s.size_of_raw_data as u64;
        if size == 0 {
            continue;
        }
        let category = classify_pe(&name);
        sections.push(SectionInfo {
            name,
            size,
            category,
        });
    }

    let arch = match pe.header.coff_header.machine {
        0x8664 => "x86_64",
        0x14c => "x86",
        0xaa64 => "aarch64",
        0x1c0 => "arm",
        0x200 => "ia64",
        _ => "unknown",
    }
    .to_string();
    let bits = if pe.is_64 { 64 } else { 32 };
    let kind = if pe.is_lib { "DLL" } else { "executable" }.to_string();
    let runtime = detect_runtime(bytes, &sections);
    let libraries: Vec<String> = pe.libraries.iter().map(|s| s.to_string()).collect();

    Ok(finish(
        path,
        file_size,
        "PE",
        arch,
        bits,
        kind,
        pe.entry as u64,
        None,
        None,
        sections,
        libraries,
        runtime,
        Vec::new(),
    ))
}

fn cstr8(name: &[u8]) -> String {
    let end = name.iter().position(|b| *b == 0).unwrap_or(name.len());
    String::from_utf8_lossy(&name[..end]).to_string()
}

#[allow(clippy::too_many_arguments)]
fn finish(
    path: &str,
    file_size: u64,
    format: &str,
    arch: String,
    bits: u8,
    kind: String,
    entry: u64,
    interpreter: Option<String>,
    soname: Option<String>,
    mut sections: Vec<SectionInfo>,
    libraries: Vec<String>,
    runtime: String,
    notes: Vec<String>,
) -> BinaryReport {
    sections.sort_by(|a, b| b.size.cmp(&a.size));

    let mut categories: Vec<(&'static str, u64)> = Vec::new();
    for cat in CATEGORY_ORDER {
        let sum: u64 = sections
            .iter()
            .filter(|s| s.category == cat)
            .map(|s| s.size)
            .sum();
        if sum > 0 {
            categories.push((cat, sum));
        }
    }

    let covered: u64 = categories.iter().map(|(_, v)| *v).sum();
    let unaccounted = if sections.is_empty() {
        0
    } else {
        file_size.saturating_sub(covered)
    };

    let findings = binary_findings(file_size, &categories, &runtime, unaccounted);

    BinaryReport {
        path: path.to_string(),
        file_size,
        format: format.to_string(),
        arch,
        bits,
        kind,
        entry,
        interpreter,
        soname,
        runtime,
        sections,
        categories,
        unaccounted,
        libraries,
        findings,
        notes,
    }
}

fn binary_findings(
    total: u64,
    cats: &[(&'static str, u64)],
    runtime: &str,
    unaccounted: u64,
) -> Vec<Finding> {
    let get = |key: &str| -> u64 {
        cats.iter()
            .find(|(c, _)| *c == key)
            .map(|(_, v)| *v)
            .unwrap_or(0)
    };
    let mut out: Vec<Finding> = Vec::new();

    let debug = get("debug");
    let symbols = get("symbols");
    let unwind = get("unwind");

    if debug > 0 {
        let pct = percent(debug, total);
        let sev = if pct >= 10.0 {
            Severity::High
        } else if pct >= 1.0 {
            Severity::Medium
        } else {
            Severity::Low
        };
        out.push(Finding::new(
            sev,
            "Debug info embedded (DWARF)",
            debug,
            false,
            format!(
                "{} ({:.1}% of file) in .debug_* sections. Not needed at runtime.",
                human(debug),
                pct
            ),
            "strip --strip-debug <bin>  ·  rust: [profile.release] debug = false  ·  keep a split .debug file if you need backtraces",
        ));
    }

    if symbols > 0 {
        let pct = percent(symbols, total);
        let sev = if pct >= 5.0 {
            Severity::High
        } else if pct >= 1.0 {
            Severity::Medium
        } else {
            Severity::Low
        };
        let fix = if runtime == "Go" {
            "go build -ldflags=\"-s -w\"  ·  strip --strip-all <bin>"
        } else {
            "strip --strip-all <bin>  ·  rust: [profile.release] strip = true  ·  keep symbols in a separate file if needed"
        };
        out.push(Finding::new(
            sev,
            "Static symbol table present",
            symbols,
            false,
            format!(
                "{} ({:.1}% of file) in .symtab/.strtab (or COFF symbols). Not needed at runtime.",
                human(symbols),
                pct
            ),
            fix,
        ));
    }

    if unwind > 256 * 1024 && percent(unwind, total) >= 5.0 {
        let estimated = unwind * 45 / 100;
        out.push(Finding::new(
            Severity::Medium,
            "Unwind tables are large",
            estimated,
            true,
            format!(
                "{} ({:.1}% of file) in .eh_frame / .gcc_except_table / .pdata. Only needed for backtraces and C++ exceptions.",
                human(unwind),
                percent(unwind, total)
            ),
            "rust: panic = \"abort\" in [profile.release]  ·  C/C++: -fno-asynchronous-unwind-tables -fno-unwind-tables (breaks C++ exceptions and backtraces)",
        ));
    }

    if runtime == "Rust" && total > 1024 * 1024 {
        let estimated = total * 20 / 100;
        out.push(Finding::new(
            Severity::Info,
            "Rust binary: shrink the release profile",
            estimated,
            true,
            format!(
                "Strip findings aside, the file is {}. opt-level=\"z\", LTO and one codegen unit typically cut another 15-40%.",
                human(total)
            ),
            "[profile.release] opt-level = \"z\"  ·  lto = true  ·  codegen-units = 1  ·  panic = \"abort\"  ·  strip = true",
        ));
    }

    if runtime == "Go" {
        out.push(Finding::new(
            Severity::Info,
            "Go runtime metadata cannot be stripped",
            0,
            false,
            "Go embeds runtime tables (.gopclntab, type info) needed for panics, GC and stack traces. -s -w removes only symbols and DWARF.",
            "go build -ldflags=\"-s -w\" -trimpath  ·  CGO_ENABLED=0 for a static binary",
        ));
    }

    if unaccounted > 1024 * 1024 && percent(unaccounted, total) >= 5.0 {
        out.push(Finding::new(
            Severity::Low,
            "Bytes outside any section",
            0,
            true,
            format!(
                "{} ({:.1}% of file) is headers, alignment padding, or appended data (signatures, overlays, embedded archives).",
                human(unaccounted),
                percent(unaccounted, total)
            ),
            "Inspect with `tail` / `strings`; UPX --best shrinks on disk 50-70% but hurts startup, memory and AV heuristics",
        ));
    }

    // Stable sort: biggest potential savings first, zero-saving tips last.
    out.sort_by(|a, b| b.savings.cmp(&a.savings));
    out
}

fn detect_runtime(bytes: &[u8], sections: &[SectionInfo]) -> String {
    // Dedicated Go sections are unambiguous.
    if sections
        .iter()
        .any(|s| s.name == ".gopclntab" || s.name == ".gosymtab" || s.name == ".go.buildinfo")
    {
        return "Go".to_string();
    }
    let probe = &bytes[..bytes.len().min(8 * 1024 * 1024)];
    // Rust markers come first: stripped release binaries still embed panic strings
    // and rustc source paths, while plain words like "Go build ID" can show up in
    // any binary — including xray itself, which carries them as string literals.
    if contains(probe, b"rust_begin_unwind")
        || contains(probe, b"rust_eh_personality")
        || contains(probe, b"core::panicking")
        || contains(probe, b"/rustc/")
        || contains(probe, b"rustc version")
    {
        return "Rust".to_string();
    }
    if contains(probe, b"Go buildinf:") || contains(probe, b"Go build ID:") {
        return "Go".to_string();
    }
    "native (C/C++/other)".to_string()
}

fn contains(haystack: &[u8], needle: &[u8]) -> bool {
    if needle.is_empty() || haystack.len() < needle.len() {
        return false;
    }
    haystack.windows(needle.len()).any(|w| w == needle)
}

fn classify_elf(name: &str) -> &'static str {
    if name.starts_with(".debug") || name.starts_with(".zdebug") {
        "debug"
    } else if name == ".symtab" || name == ".strtab" {
        "symbols"
    } else if name == ".dynsym"
        || name == ".dynstr"
        || name == ".gnu.hash"
        || name == ".hash"
        || name.starts_with(".gnu.version")
        || name.starts_with(".rela")
        || name.starts_with(".rel.")
        || name == ".dynamic"
        || name == ".got"
        || name == ".got.plt"
        || name.starts_with(".plt")
        || name == ".interp"
    {
        "linkage"
    } else if name == ".text"
        || name.starts_with(".text.")
        || name == ".init"
        || name == ".fini"
    {
        "code"
    } else if name.starts_with(".rodata") || name == ".srodata" {
        "rodata"
    } else if name == ".eh_frame"
        || name == ".eh_frame_hdr"
        || name == ".gcc_except_table"
        || name.starts_with(".ARM.ex")
    {
        "unwind"
    } else if name.starts_with(".data")
        || name.starts_with(".tdata")
        || name == ".init_array"
        || name == ".fini_array"
        || name == ".preinit_array"
        || name == ".jcr"
    {
        "data"
    } else if name == ".comment"
        || name.starts_with(".note")
        || name.starts_with(".gnu.build")
        || name == ".gnu_debuglink"
        || name == ".gnu_debugaltlink"
    {
        "notes"
    } else {
        "other"
    }
}

fn classify_pe(name: &str) -> &'static str {
    let n = name.to_ascii_lowercase();
    if n.starts_with(".debug") || n.starts_with(".zdebug") {
        "debug"
    } else if n == ".text" || n.starts_with(".text$") {
        "code"
    } else if n == ".rdata" {
        "rodata"
    } else if n == ".data" || n == ".tls" {
        "data"
    } else if n == ".pdata" || n == ".xdata" {
        "unwind"
    } else if n == ".rsrc" {
        "resources"
    } else if n == ".reloc" || n == ".edata" || n == ".idata" {
        "linkage"
    } else {
        "other"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn elf_categories() {
        assert_eq!(classify_elf(".debug_info"), "debug");
        assert_eq!(classify_elf(".symtab"), "symbols");
        assert_eq!(classify_elf(".text.unlikely"), "code");
        assert_eq!(classify_elf(".rodata.str1.1"), "rodata");
        assert_eq!(classify_elf(".eh_frame"), "unwind");
        assert_eq!(classify_elf(".data.rel.ro"), "data");
        assert_eq!(classify_elf(".rela.dyn"), "linkage");
        assert_eq!(classify_elf(".comment"), "notes");
        assert_eq!(classify_elf(".custom"), "other");
    }

    #[test]
    fn pe_categories() {
        assert_eq!(classify_pe(".text"), "code");
        assert_eq!(classify_pe(".rdata"), "rodata");
        assert_eq!(classify_pe(".pdata"), "unwind");
        assert_eq!(classify_pe(".rsrc"), "resources");
        assert_eq!(classify_pe(".debug_info"), "debug");
    }

    #[test]
    fn cstr8_stops_at_nul() {
        assert_eq!(cstr8(b".text\0\0\0"), ".text");
        assert_eq!(cstr8(b"12345678"), "12345678");
    }

    #[test]
    fn runtime_detection_self_does_not_flip_to_go() {
        // A Rust binary that embeds Go marker words as plain strings (xray itself)
        // must still be reported as Rust.
        let mut bytes = Vec::new();
        bytes.extend_from_slice(b"....Go build ID....Go buildinf:....gopclntab....");
        bytes.extend_from_slice(b"..../rustc/hash/library/std/src....rust_begin_unwind....");
        assert_eq!(detect_runtime(&bytes, &[]), "Rust");
        // Go binary with only its own markers.
        assert_eq!(detect_runtime(b"xxxx\xff Go buildinf:yyyy", &[]), "Go");
        // A .gopclntab section wins even without strings.
        let go_sec = SectionInfo {
            name: ".gopclntab".to_string(),
            size: 1,
            category: "rodata",
        };
        assert_eq!(detect_runtime(b"", &[go_sec]), "Go");
        assert_eq!(detect_runtime(b"plain bytes", &[]), "native (C/C++/other)");
    }
}
