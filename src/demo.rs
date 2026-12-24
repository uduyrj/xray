//! Built-in synthetic demo data: `xray demo` works without Docker and gives the
//! README/gifs something deterministic to show.

use crate::docker::ImageRow;
use crate::fmt::human;
use crate::model::{
    BinaryReport, DirEntry, FileEntry, Finding, ImageReport, LayerInfo, SectionInfo, Severity,
};

fn fake_id(seed: &str) -> String {
    let mut s = String::from("sha256:");
    while s.len() < 71 {
        s.push_str(seed);
    }
    s.truncate(71);
    s
}

pub fn demo_images() -> Vec<ImageRow> {
    vec![
        ImageRow {
            id: fake_id("3f9c2a7b1d4e5f60"),
            name: "acme/storefront:1.14.2".to_string(),
            size: 65_741_924,
            created: 1_767_225_600,
            containers: 2,
        },
        ImageRow {
            id: fake_id("a71b0c4d2e8f1935"),
            name: "postgres:16-alpine".to_string(),
            size: 94_371_840,
            created: 1_764_000_000,
            containers: 1,
        },
        ImageRow {
            id: fake_id("5c0d9e6f1a2b3c4d"),
            name: "redis:7-alpine".to_string(),
            size: 41_209_856,
            created: 1_762_000_000,
            containers: 0,
        },
        ImageRow {
            id: fake_id("9e8d7c6b5a493827"),
            name: "ghcr.io/acme/worker:0.9.3".to_string(),
            size: 152_043_520,
            created: 1_759_000_000,
            containers: 0,
        },
        ImageRow {
            id: fake_id("0f1e2d3c4b5a6978"),
            name: "alpine:3.20".to_string(),
            size: 7_340_032,
            created: 1_758_000_000,
            containers: 0,
        },
    ]
}

pub fn demo_image_report() -> ImageReport {
    let layers = vec![
        LayerInfo {
            index: 1,
            id: "4f2c1a9b7e3d".to_string(),
            size: 78_400_000,
            compressed: 27_900_000,
            created_by: "ADD file:6b1c1f0e2a9d4c8b7e5f3a1d0c9b8a7f6e5d4c3b2a1f0e9d8c7b6a5f4e3d2c1b in /".to_string(),
            files: 1_180,
            top_dirs: vec![
                ("usr/lib/x86_64-linux-gnu".to_string(), 24_800_000),
                ("usr/share".to_string(), 11_200_000),
                ("usr/bin".to_string(), 9_400_000),
            ],
        },
        LayerInfo {
            index: 2,
            id: "8c7b6a5f4e3d".to_string(),
            size: 41_700_000,
            compressed: 15_800_000,
            created_by: "RUN /bin/sh -c apt-get update && apt-get install -y --no-install-recommends nginx ca-certificates curl # buildkit".to_string(),
            files: 412,
            top_dirs: vec![
                ("var/lib/apt".to_string(), 8_900_000),
                ("usr/share".to_string(), 7_400_000),
                ("var/cache/apt".to_string(), 4_200_000),
            ],
        },
        LayerInfo {
            index: 3,
            id: "2d3e4f5a6b7c".to_string(),
            size: 0,
            compressed: 1_024,
            created_by: "RUN /bin/sh -c rm -rf /var/lib/apt/lists/* # buildkit".to_string(),
            files: 0,
            top_dirs: vec![],
        },
        LayerInfo {
            index: 4,
            id: "b1c2d3e4f5a6".to_string(),
            size: 68_300_000,
            compressed: 21_400_000,
            created_by: "COPY /app /app # buildkit".to_string(),
            files: 1_540,
            top_dirs: vec![
                ("app/node_modules/@next/swc-linux-x64-gnu".to_string(), 41_200_000),
                ("app/node_modules/typescript".to_string(), 7_900_000),
                ("root/.npm/_cacache".to_string(), 4_600_000),
            ],
        },
        LayerInfo {
            index: 5,
            id: "e9f0a1b2c3d4".to_string(),
            size: 2_100_000,
            compressed: 640_000,
            created_by: "COPY dist /app/dist # buildkit".to_string(),
            files: 34,
            top_dirs: vec![
                ("app/dist".to_string(), 1_240_000),
                ("app".to_string(), 30_000),
            ],
        },
        LayerInfo {
            index: 6,
            id: "77aa88bb99cc".to_string(),
            size: 0,
            compressed: 900,
            created_by: "CMD [\"node\" \"server.js\"]".to_string(),
            files: 0,
            top_dirs: vec![],
        },
    ];

    let top_files = vec![
        f("app/node_modules/@next/swc-linux-x64-gnu/next-swc.linux-x64-gnu.node", 41_200_000, 4),
        f("var/lib/apt/lists/deb.debian.org_debian_dists_bookworm_main_binary-amd64_Packages", 8_900_000, 2),
        f("usr/lib/x86_64-linux-gnu/libcrypto.so.3", 4_700_000, 1),
        f("app/node_modules/typescript/lib/tsc.js", 3_900_000, 4),
        f("usr/local/bin/node", 3_400_000, 4),
        f("app/node_modules/.cache/eslint/index.json", 1_900_000, 4),
        f("app/dist/bundle.js", 980_000, 5),
        f("usr/lib/x86_64-linux-gnu/libssl.so.3", 780_000, 1),
        f("usr/share/doc/nginx/changelog.gz", 320_000, 2),
        f("app/server.js", 12_400, 5),
    ];

    let top_dirs = vec![
        d("app/node_modules", 58_900_000),
        d("usr/lib/x86_64-linux-gnu", 24_800_000),
        d("usr/share", 18_600_000),
        d("usr/bin", 9_400_000),
        d("var/lib/apt", 8_900_000),
        d("app", 7_900_000),
        d("root/.npm", 4_600_000),
        d("var/cache/apt", 4_200_000),
    ];

    let nm = 58_900_000u64;
    let apt_lists = 8_900_000u64;
    let hidden = 9_040_000u64;
    let npm_cache = 4_600_000u64;
    let apt_cache = 4_200_000u64;
    let docs = 2_400_000u64;
    let findings = vec![
        Finding::new(
            Severity::High,
            "node_modules shipped in the image",
            nm,
            false,
            format!(
                "{} in 1512 file(s) across 1 layer(s). Verify the app actually needs these at runtime: a bundled static build (vite/webpack/Next export) needs only dist/.",
                human(nm)
            ),
            "Static build: COPY --from=builder /app/dist ...  ·  Node runtime: npm ci --omit=dev and drop devDependencies",
        ),
        Finding::new(
            Severity::Medium,
            "APT package lists left in the image",
            apt_lists,
            false,
            format!(
                "{} in 14 file(s) across 1 layer(s). Only needed to resolve package names while building.",
                human(apt_lists)
            ),
            "rm -rf /var/lib/apt/lists/* in the SAME RUN as apt-get install",
        ),
        Finding::new(
            Severity::Medium,
            "Earlier layers hold data hidden by later layers",
            hidden,
            false,
            format!(
                "{} of files overwritten or deleted (whiteouts) in newer layers still live in the older layer tarballs — they are still stored, pulled and pushed.",
                human(hidden)
            ),
            "Create and delete files in the same RUN; reorder COPY/RUN steps; squash only as a last resort (docker build --squash is experimental)",
        ),
        Finding::new(
            Severity::Medium,
            "npm cache in the image",
            npm_cache,
            false,
            format!(
                "{} in 96 file(s) across 1 layer(s). Content-addressable cache under ~/.npm/_cacache.",
                human(npm_cache)
            ),
            "npm ci --omit=dev && npm cache clean --force, or use a multi-stage build",
        ),
        Finding::new(
            Severity::Medium,
            "APT .deb cache kept",
            apt_cache,
            false,
            format!(
                "{} in 9 file(s) across 1 layer(s). Downloaded packages are never reused after install.",
                human(apt_cache)
            ),
            "apt-get clean && rm -rf /var/cache/apt/* in the same RUN",
        ),
        Finding::new(
            Severity::Low,
            "Man pages, docs and info files installed",
            docs,
            false,
            format!(
                "{} in 310 file(s) across 2 layer(s). Documentation is rarely read inside a container.",
                human(docs)
            ),
            "Debian: add path-exclude=/usr/share/man/* and /usr/share/doc/* to /etc/dpkg/dpkg.cfg.d/ (or use a slim/distroless base)",
        ),
    ];

    ImageReport {
        name: "acme/storefront:1.14.2".to_string(),
        os_arch: "linux/amd64".to_string(),
        os_name: "Debian GNU/Linux 12 (bookworm)".to_string(),
        cmd: "docker-entrypoint.sh node server.js".to_string(),
        working_dir: "/app".to_string(),
        user: "node".to_string(),
        env_count: 9,
        total: 190_500_000,
        compressed_total: 65_741_924,
        hidden_waste: 9_040_000,
        layers,
        top_files,
        top_dirs,
        total_files: 3_166,
        findings,
        notes: vec!["Demo data — numbers are synthetic.".to_string()],
    }
}

fn f(path: &str, size: u64, layer: usize) -> FileEntry {
    FileEntry {
        path: path.to_string(),
        size,
        layer,
    }
}

fn d(path: &str, size: u64) -> DirEntry {
    DirEntry {
        path: path.to_string(),
        size,
    }
}

/// Reserved for a future `xray demo --binary` screen; kept so the synthetic binary
/// data stays in sync with the report model.
#[allow(dead_code)]
pub fn demo_binary_report() -> BinaryReport {
    let sections = vec![
        s(".debug_info", 1_620_000, "debug"),
        s(".debug_line", 310_000, "debug"),
        s(".debug_str", 280_000, "debug"),
        s(".debug_abbrev", 24_000, "debug"),
        s(".text", 2_180_000, "code"),
        s(".rodata", 1_310_000, "rodata"),
        s(".eh_frame", 720_000, "unwind"),
        s(".eh_frame_hdr", 32_000, "unwind"),
        s(".symtab", 610_000, "symbols"),
        s(".strtab", 420_000, "symbols"),
        s(".data.rel.ro", 96_000, "data"),
        s(".data", 24_000, "data"),
        s(".rela.dyn", 58_000, "linkage"),
        s(".dynsym", 42_000, "linkage"),
        s(".dynstr", 27_000, "linkage"),
        s(".got", 11_000, "linkage"),
        s(".gnu.hash", 8_000, "linkage"),
        s(".comment", 900, "notes"),
    ];

    let findings = vec![
        Finding::new(
            Severity::High,
            "Debug info embedded (DWARF)",
            2_234_000,
            false,
            "2.1 MB (26.4% of file) in .debug_* sections. Not needed at runtime.",
            "strip --strip-debug <bin>  ·  rust: [profile.release] debug = false  ·  keep a split .debug file if you need backtraces",
        ),
        Finding::new(
            Severity::Info,
            "Rust binary: shrink the release profile",
            1_690_000,
            true,
            "Strip findings aside, the file is 8.1 MB. opt-level=\"z\", LTO and one codegen unit typically cut another 15-40%.",
            "[profile.release] opt-level = \"z\"  ·  lto = true  ·  codegen-units = 1  ·  panic = \"abort\"  ·  strip = true",
        ),
        Finding::new(
            Severity::High,
            "Static symbol table present",
            1_030_000,
            false,
            "1.0 MB (12.2% of file) in .symtab/.strtab (or COFF symbols). Not needed at runtime.",
            "strip --strip-all <bin>  ·  rust: [profile.release] strip = true  ·  keep symbols in a separate file if needed",
        ),
        Finding::new(
            Severity::Medium,
            "Unwind tables are large",
            338_400,
            true,
            "752.0 KB (8.9% of file) in .eh_frame / .gcc_except_table / .pdata. Only needed for backtraces and C++ exceptions.",
            "rust: panic = \"abort\" in [profile.release]  ·  C/C++: -fno-asynchronous-unwind-tables -fno-unwind-tables (breaks C++ exceptions and backtraces)",
        ),
    ];

    BinaryReport {
        path: "target/release/xray-demo".to_string(),
        file_size: 8_450_000,
        format: "ELF".to_string(),
        arch: "x86_64".to_string(),
        bits: 64,
        kind: "executable".to_string(),
        entry: 0x2f4a0,
        interpreter: Some("/lib64/ld-linux-x86-64.so.2".to_string()),
        soname: None,
        runtime: "Rust".to_string(),
        sections,
        categories: vec![
            ("code", 2_180_000),
            ("rodata", 1_310_000),
            ("data", 120_000),
            ("unwind", 752_000),
            ("linkage", 146_000),
            ("symbols", 1_030_000),
            ("debug", 2_234_000),
            ("notes", 900),
        ],
        unaccounted: 676_200,
        libraries: vec![
            "libc.so.6".to_string(),
            "libgcc_s.so.1".to_string(),
            "libm.so.6".to_string(),
            "ld-linux-x86-64.so.2".to_string(),
        ],
        findings,
        notes: vec!["Demo data — numbers are synthetic.".to_string()],
    }
}

fn s(name: &str, size: u64, category: &'static str) -> SectionInfo {
    SectionInfo {
        name: name.to_string(),
        size,
        category,
    }
}
