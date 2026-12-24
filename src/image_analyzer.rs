//! Docker image size analysis for `docker save` (classic) and OCI layout tar archives.

use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::{BufReader, Cursor, Read};
use std::path::Path;

use anyhow::{anyhow, Context, Result};
use flate2::read::GzDecoder;
use serde::Deserialize;
use tar::Archive;

use crate::fmt::{human, percent};
use crate::model::{DirEntry, FileEntry, Finding, ImageReport, LayerInfo, Severity};

const TOP_FILES: usize = 150;
const TOP_DIRS: usize = 40;
const MAX_SMALL_BLOB: u64 = 8 * 1024 * 1024;

// ---------------------------------------------------------------------------
// serde structs for manifest.json / OCI layout / image config
// ---------------------------------------------------------------------------

#[derive(Deserialize, Default)]
struct ManifestEntry {
    #[serde(rename = "Config", default)]
    config: String,
    #[serde(rename = "Layers", default)]
    layers: Vec<String>,
    #[serde(rename = "RepoTags", default)]
    repo_tags: Option<Vec<String>>,
}

#[derive(Deserialize, Default)]
struct OciIndex {
    #[serde(default)]
    manifests: Vec<OciDesc>,
}

#[derive(Deserialize, Default, Clone)]
struct OciDesc {
    #[serde(default)]
    digest: String,
}

#[derive(Deserialize, Default)]
struct OciManifest {
    #[serde(default)]
    config: OciDesc,
    #[serde(default)]
    layers: Vec<OciDesc>,
}

#[derive(Deserialize, Default)]
struct ImageConfigFile {
    #[serde(default)]
    architecture: Option<String>,
    #[serde(default)]
    os: Option<String>,
    #[serde(default)]
    config: Option<ConfigBlob>,
    #[serde(default)]
    history: Vec<HistoryEntry>,
}

#[derive(Deserialize, Default)]
struct ConfigBlob {
    #[serde(rename = "Cmd", default)]
    cmd: Option<Vec<String>>,
    #[serde(rename = "Entrypoint", default)]
    entrypoint: Option<Vec<String>>,
    #[serde(rename = "Env", default)]
    env: Option<Vec<String>>,
    #[serde(rename = "WorkingDir", default)]
    working_dir: Option<String>,
    #[serde(rename = "User", default)]
    user: Option<String>,
}

#[derive(Deserialize, Default)]
struct HistoryEntry {
    #[serde(default)]
    created_by: Option<String>,
    #[serde(default)]
    empty_layer: Option<bool>,
}

// ---------------------------------------------------------------------------
// Public entry point
// ---------------------------------------------------------------------------

pub fn analyze_save_tar(path: &Path, display_name: &str) -> Result<ImageReport> {
    // Pass 1: index outer tar entries, buffer small metadata (manifests, configs, blobs).
    let file = File::open(path).with_context(|| format!("cannot open {}", path.display()))?;
    let (outer_sizes, small) = scan_outer(BufReader::new(file))?;
    let (layer_paths, cfg, tag) = resolve_meta(&small)?;
    if layer_paths.is_empty() {
        return Err(anyhow!("image archive contains no layers"));
    }

    // Pass 2: analyze each layer tarball (streamed through gzip when needed).
    let layer_set: HashSet<&str> = layer_paths.iter().map(|s| s.as_str()).collect();
    let mut analyses: HashMap<String, std::result::Result<LayerAnalysis, String>> = HashMap::new();
    {
        let file = File::open(path).with_context(|| format!("cannot open {}", path.display()))?;
        let mut archive = Archive::new(BufReader::new(file));
        for entry in archive.entries().context("read outer tar archive")? {
            let entry = entry.context("read tar entry")?;
            let raw = entry
                .path()
                .context("tar entry path")?
                .to_string_lossy()
                .to_string();
            let name = norm_path(&raw);
            if layer_set.contains(name.as_str()) && entry.header().entry_type().is_file() {
                let res = analyze_layer(entry).map_err(|e| format!("{e:#}"));
                analyses.insert(name, res);
            }
        }
    }

    // Layer order comes from the manifest, never from tar entry order.
    let non_empty: Vec<&HistoryEntry> = cfg
        .history
        .iter()
        .filter(|h| !h.empty_layer.unwrap_or(false))
        .collect();
    let history_ok = non_empty.len() == layer_paths.len();
    let created_by: Vec<String> = if history_ok {
        non_empty
            .iter()
            .map(|h| clean_created_by(h.created_by.as_deref().unwrap_or("")))
            .collect()
    } else {
        vec![String::new(); layer_paths.len()]
    };

    let mut tracked: HashMap<String, (u64, usize)> = HashMap::new();
    let mut dir_sizes: HashMap<String, u64> = HashMap::new();
    let mut all_files: Vec<FileEntry> = Vec::new();
    let mut layer_infos: Vec<LayerInfo> = Vec::new();
    let mut hidden: u64 = 0;
    let mut total: u64 = 0;
    let mut compressed_total: u64 = 0;
    let mut total_files: u64 = 0;
    let mut notes: Vec<String> = Vec::new();
    let mut os_name: Option<String> = None;

    if !history_ok {
        notes.push(
            "Layer history is missing or does not line up with rootfs layers — created_by commands omitted."
                .to_string(),
        );
    }

    for (i, lp) in layer_paths.iter().enumerate() {
        let compressed = outer_sizes.get(lp).copied().unwrap_or(0);
        compressed_total = compressed_total.saturating_add(compressed);
        let mut info = LayerInfo {
            index: i + 1,
            id: layer_short(lp),
            size: 0,
            compressed,
            created_by: created_by.get(i).cloned().unwrap_or_default(),
            files: 0,
            top_dirs: Vec::new(),
        };

        match analyses.remove(lp) {
            Some(Ok(la)) => {
                info.size = la.size;
                info.files = la.files;
                total = total.saturating_add(la.size);
                total_files += la.files;

                let mut dirs: Vec<(String, u64)> = la.dirs.into_iter().collect();
                dirs.sort_by(|a, b| b.1.cmp(&a.1));
                dirs.truncate(3);
                info.top_dirs = dirs;

                // Whiteouts only hide LOWER layers: apply them before adding this
                // layer's own entries (an opaque marker in dir D must not erase files
                // that this same layer adds under D).
                for (dir, base) in la.whiteouts {
                    apply_whiteout(&mut tracked, &dir, &base, &mut hidden);
                }
                for (p, s) in la.entries {
                    *dir_sizes.entry(key_dir(&p)).or_insert(0) += s;
                    if let Some((old, old_i)) = tracked.insert(p.clone(), (s, i)) {
                        if old_i != i {
                            hidden = hidden.saturating_add(old);
                        }
                    }
                    all_files.push(FileEntry {
                        path: p,
                        size: s,
                        layer: i + 1,
                    });
                }
                if let Some(n) = la.os_name {
                    os_name = Some(n);
                }
            }
            Some(Err(e)) => notes.push(format!("Layer {} could not be decoded: {}", i + 1, e)),
            None => notes.push(format!("Layer {} ({}) is missing from the archive", i + 1, lp)),
        }
        layer_infos.push(info);
    }

    // Heuristic findings over all files (files sorted later only for display).
    let mut findings: Vec<Finding> = waste_findings(&all_files, total);

    if hidden > 1024 * 1024 && percent(hidden, total) >= 1.0 {
        let sev = if percent(hidden, total) >= 5.0 || hidden >= 50 * 1024 * 1024 {
            Severity::High
        } else {
            Severity::Medium
        };
        findings.push(Finding::new(
            sev,
            "Earlier layers hold data hidden by later layers",
            hidden,
            false,
            format!(
                "{} of files overwritten or deleted (whiteouts) in newer layers still live in the older layer tarballs — they are still stored, pulled and pushed.",
                human(hidden)
            ),
            "Create and delete files in the same RUN; reorder COPY/RUN steps; squash only as a last resort (docker build --squash is experimental)",
        ));
    }
    findings.sort_by(|a, b| b.savings.cmp(&a.savings));

    all_files.sort_by(|a, b| b.size.cmp(&a.size));
    let top_files: Vec<FileEntry> = all_files.iter().take(TOP_FILES).cloned().collect();

    let mut dir_list: Vec<DirEntry> = dir_sizes
        .into_iter()
        .map(|(path, size)| DirEntry { path, size })
        .collect();
    dir_list.sort_by(|a, b| b.size.cmp(&a.size));
    dir_list.truncate(TOP_DIRS);

    let blob = cfg.config.unwrap_or_default();
    let join = |v: &Option<Vec<String>>| v.as_ref().map(|x| x.join(" ")).unwrap_or_default();
    let ep = join(&blob.entrypoint);
    let cmd = join(&blob.cmd);
    let full_cmd = match (ep.is_empty(), cmd.is_empty()) {
        (true, true) => "(none — base image default)".to_string(),
        (false, true) => ep,
        (true, false) => cmd,
        (false, false) => format!("{ep} {cmd}"),
    };
    let os_arch = match (cfg.os.as_deref(), cfg.architecture.as_deref()) {
        (Some(o), Some(a)) => format!("{o}/{a}"),
        (None, Some(a)) => a.to_string(),
        (Some(o), None) => o.to_string(),
        _ => "-".to_string(),
    };
    let name = tag.unwrap_or_else(|| display_name.to_string());
    let working_dir = blob
        .working_dir
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "/".to_string());
    let user = blob
        .user
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "root (default)".to_string());
    let env_count = blob.env.as_ref().map(|v| v.len()).unwrap_or(0);

    Ok(ImageReport {
        name,
        os_arch,
        os_name: os_name.unwrap_or_default(),
        cmd: full_cmd,
        working_dir,
        user,
        env_count,
        total,
        compressed_total,
        hidden_waste: hidden,
        layers: layer_infos,
        top_files,
        top_dirs: dir_list,
        total_files,
        findings,
        notes,
    })
}

// ---------------------------------------------------------------------------
// Outer archive: pass 1 + metadata resolution
// ---------------------------------------------------------------------------

fn scan_outer<R: Read>(reader: R) -> Result<(HashMap<String, u64>, HashMap<String, Vec<u8>>)> {
    let mut archive = Archive::new(reader);
    let mut sizes: HashMap<String, u64> = HashMap::new();
    let mut small: HashMap<String, Vec<u8>> = HashMap::new();

    for entry in archive.entries().context("read outer tar archive")? {
        let mut entry = entry.context("read tar entry")?;
        if !entry.header().entry_type().is_file() {
            continue;
        }
        let raw = entry
            .path()
            .context("tar entry path")?
            .to_string_lossy()
            .to_string();
        let path = norm_path(&raw);
        let size = entry.size();
        let buffered = size <= MAX_SMALL_BLOB
            && (path.ends_with(".json") || path == "manifest.json" || path.starts_with("blobs/"));
        if buffered {
            let mut buf = Vec::with_capacity(size as usize);
            entry
                .read_to_end(&mut buf)
                .with_context(|| format!("read {path}"))?;
            small.insert(path.clone(), buf);
        }
        sizes.insert(path, size);
    }
    Ok((sizes, small))
}

fn resolve_meta(
    small: &HashMap<String, Vec<u8>>,
) -> Result<(Vec<String>, ImageConfigFile, Option<String>)> {
    // Classic `docker save` manifest first; newer engines often ship it alongside OCI layout.
    if let Some(bytes) = small.get("manifest.json") {
        if let Ok(list) = serde_json::from_slice::<Vec<ManifestEntry>>(bytes) {
            if let Some(entry) = list.into_iter().find(|e| !e.layers.is_empty()) {
                let cfg_bytes = small
                    .get(&norm_path(&entry.config))
                    .cloned()
                    .unwrap_or_default();
                let cfg: ImageConfigFile = serde_json::from_slice(&cfg_bytes).unwrap_or_default();
                let tag = entry
                    .repo_tags
                    .and_then(|t| t.into_iter().next())
                    .filter(|t| !t.is_empty());
                let layers = entry.layers.iter().map(|p| norm_path(p)).collect();
                return Ok((layers, cfg, tag));
            }
        }
    }

    // OCI image layout.
    if let Some(bytes) = small.get("index.json") {
        let index: OciIndex = serde_json::from_slice(bytes).context("parse index.json")?;
        let first = index
            .manifests
            .first()
            .ok_or_else(|| anyhow!("index.json has no manifests"))?;
        let manifest = resolve_oci_manifest(small, &first.digest, 0)?;
        let cfg_bytes = small
            .get(&digest_to_blob(&manifest.config.digest))
            .cloned()
            .unwrap_or_default();
        let cfg: ImageConfigFile = serde_json::from_slice(&cfg_bytes).unwrap_or_default();
        let layers = manifest
            .layers
            .iter()
            .map(|l| digest_to_blob(&l.digest))
            .collect();
        return Ok((layers, cfg, None));
    }

    Err(anyhow!(
        "not a docker-save or OCI archive: manifest.json / index.json not found"
    ))
}

fn resolve_oci_manifest(
    small: &HashMap<String, Vec<u8>>,
    digest: &str,
    depth: usize,
) -> Result<OciManifest> {
    if depth > 4 {
        return Err(anyhow!("OCI index nesting is too deep"));
    }
    let path = digest_to_blob(digest);
    let bytes = small
        .get(&path)
        .ok_or_else(|| anyhow!("blob {path} not found in archive"))?;
    let manifest: OciManifest =
        serde_json::from_slice(bytes).with_context(|| format!("parse manifest blob {path}"))?;
    if !manifest.layers.is_empty() || !manifest.config.digest.is_empty() {
        return Ok(manifest);
    }
    // Multi-platform index pointing at another index.
    let index: OciIndex =
        serde_json::from_slice(bytes).with_context(|| format!("parse index blob {path}"))?;
    let first = index
        .manifests
        .first()
        .ok_or_else(|| anyhow!("nested index {path} has no manifests"))?;
    resolve_oci_manifest(small, &first.digest, depth + 1)
}

fn digest_to_blob(digest: &str) -> String {
    match digest.split_once(':') {
        Some((alg, hex)) => format!("blobs/{alg}/{hex}"),
        None => format!("blobs/{digest}"),
    }
}

fn norm_path(p: &str) -> String {
    let mut s = p.replace('\\', "/");
    loop {
        if let Some(rest) = s.strip_prefix("./") {
            s = rest.to_string();
        } else if let Some(rest) = s.strip_prefix('/') {
            s = rest.to_string();
        } else {
            break;
        }
    }
    s
}

// ---------------------------------------------------------------------------
// Layer analysis
// ---------------------------------------------------------------------------

struct LayerAnalysis {
    files: u64,
    size: u64,
    dirs: HashMap<String, u64>,
    entries: Vec<(String, u64)>,
    whiteouts: Vec<(String, String)>,
    os_name: Option<String>,
}

fn analyze_layer<'a, R: Read + 'a>(mut reader: R) -> Result<LayerAnalysis> {
    // Peek at the magic bytes, then re-chain them in front of the stream.
    let mut magic = [0u8; 4];
    let _ = read_up_to(&mut reader, &mut magic)?;
    let chained = Cursor::new(magic.to_vec()).chain(reader);
    let boxed: Box<dyn Read + 'a> = if magic.starts_with(&[0x1f, 0x8b]) {
        Box::new(GzDecoder::new(BufReader::new(chained)))
    } else if magic.starts_with(&[0x28, 0xb5, 0x2f, 0xfd]) {
        return Err(anyhow!("zstd-compressed layer is not supported yet"));
    } else if magic.starts_with(b"BZh") {
        return Err(anyhow!("bzip2-compressed layer is not supported yet"));
    } else {
        Box::new(chained)
    };

    let mut archive = Archive::new(boxed);
    let mut out = LayerAnalysis {
        files: 0,
        size: 0,
        dirs: HashMap::new(),
        entries: Vec::new(),
        whiteouts: Vec::new(),
        os_name: None,
    };

    let entries = archive.entries().map_err(|e| anyhow!("bad inner tar: {e}"))?;
    for entry in entries {
        let mut entry = entry.map_err(|e| anyhow!("bad tar entry: {e}"))?;
        let et = entry.header().entry_type();
        if et.is_dir() {
            continue;
        }
        let raw = entry
            .path()
            .map_err(|e| anyhow!("entry path: {e}"))?
            .to_string_lossy()
            .to_string();
        let path = norm_path(&raw);
        if path.is_empty() {
            continue;
        }
        let (dir, base) = split_base(&path);
        if base.starts_with(".wh.") {
            out.whiteouts.push((dir.to_string(), base.to_string()));
            continue;
        }
        if !et.is_file() {
            continue;
        }
        let size = entry.size();
        // Newer Alpine (3.21+) and systemd distros ship /etc/os-release as a
        // symlink to ../usr/lib/os-release, so the real file lives in /usr/lib.
        let os_release = path == "etc/os-release" || path == "usr/lib/os-release";
        if os_release && size > 0 && size < 4096 {
            let mut buf = String::new();
            if entry.read_to_string(&mut buf).is_ok() {
                if let Some(name) = parse_os_release(&buf) {
                    out.os_name = Some(name);
                }
            }
        }
        if size == 0 {
            continue;
        }
        out.files += 1;
        out.size = out.size.saturating_add(size);
        *out.dirs.entry(key_dir(&path)).or_insert(0) += size;
        out.entries.push((path, size));
    }
    Ok(out)
}

fn read_up_to<R: Read>(reader: &mut R, buf: &mut [u8]) -> std::io::Result<usize> {
    let mut n = 0usize;
    while n < buf.len() {
        match reader.read(&mut buf[n..])? {
            0 => break,
            k => n += k,
        }
    }
    Ok(n)
}

fn split_base(path: &str) -> (&str, &str) {
    match path.rfind('/') {
        Some(i) => (&path[..i], &path[i + 1..]),
        None => ("", path),
    }
}

/// Non-overlapping directory bucket: the parent directory truncated to 3 components.
fn key_dir(path: &str) -> String {
    let parts: Vec<&str> = path.split('/').filter(|s| !s.is_empty()).collect();
    if parts.len() <= 1 {
        return "(root)".to_string();
    }
    let keep = (parts.len() - 1).min(3);
    parts[..keep].join("/")
}

fn parse_os_release(text: &str) -> Option<String> {
    let mut name: Option<String> = None;
    for line in text.lines() {
        if let Some(v) = line.strip_prefix("PRETTY_NAME=") {
            name = Some(v.trim().trim_matches('"').to_string());
        } else if name.is_none() {
            if let Some(v) = line.strip_prefix("NAME=") {
                name = Some(v.trim().trim_matches('"').to_string());
            }
        }
    }
    name.filter(|s| !s.is_empty())
}

fn apply_whiteout(
    tracked: &mut HashMap<String, (u64, usize)>,
    dir: &str,
    base: &str,
    hidden: &mut u64,
) {
    if base == ".wh..wh..opq" {
        // Opaque directory: everything from lower layers under `dir` is hidden.
        if dir.is_empty() {
            for (_, (s, _)) in tracked.drain() {
                *hidden = hidden.saturating_add(s);
            }
        } else {
            let prefix = format!("{dir}/");
            tracked.retain(|p, (s, _)| {
                if p.starts_with(&prefix) {
                    *hidden = hidden.saturating_add(*s);
                    false
                } else {
                    true
                }
            });
        }
        return;
    }
    if base.starts_with(".wh..wh.") {
        // aufs/overlay bookkeeping entries (.wh..wh.plnk etc.) — not real deletions.
        return;
    }
    let Some(name) = base.strip_prefix(".wh.") else {
        return;
    };
    let target = if dir.is_empty() {
        name.to_string()
    } else {
        format!("{dir}/{name}")
    };
    let prefix = format!("{target}/");
    tracked.retain(|p, (s, _)| {
        if p == &target || p.starts_with(&prefix) {
            *hidden = hidden.saturating_add(*s);
            false
        } else {
            true
        }
    });
}

fn clean_created_by(raw: &str) -> String {
    let mut s = raw.replace('\t', " ").replace('\n', " ");
    for prefix in ["/bin/sh -c #(nop) ", "/bin/sh -c ", "#(nop) "] {
        if let Some(rest) = s.strip_prefix(prefix) {
            s = rest.to_string();
            break;
        }
    }
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn layer_short(path: &str) -> String {
    if let Some(rest) = path.strip_prefix("blobs/") {
        let file = rest.rsplit('/').next().unwrap_or(rest);
        return file.chars().take(12).collect();
    }
    path.split('/').next().unwrap_or(path).chars().take(12).collect()
}

// ---------------------------------------------------------------------------
// Waste heuristics
// ---------------------------------------------------------------------------

struct CatRule {
    key: &'static str,
    title: &'static str,
    note: &'static str,
    fix: &'static str,
}

const CAT_RULES: &[CatRule] = &[
    CatRule {
        key: "apt_lists",
        title: "APT package lists left in the image",
        note: "Only needed to resolve package names while building.",
        fix: "rm -rf /var/lib/apt/lists/* in the SAME RUN as apt-get install",
    },
    CatRule {
        key: "apt_cache",
        title: "APT .deb cache kept",
        note: "Downloaded packages are never reused after install.",
        fix: "apt-get clean && rm -rf /var/cache/apt/* in the same RUN",
    },
    CatRule {
        key: "apk_cache",
        title: "apk package cache kept",
        note: "Alpine keeps an index cache unless told otherwise.",
        fix: "apk add --no-cache",
    },
    CatRule {
        key: "rpm_cache",
        title: "yum/dnf cache kept",
        note: "Package metadata and rpm cache left behind.",
        fix: "yum clean all / dnf clean all in the same RUN",
    },
    CatRule {
        key: "pip_cache",
        title: "pip download cache in the image",
        note: "Wheels downloaded during install stay in $HOME/.cache/pip.",
        fix: "pip install --no-cache-dir (or ENV PIP_NO_CACHE_DIR=1)",
    },
    CatRule {
        key: "npm_cache",
        title: "npm cache in the image",
        note: "Content-addressable cache under ~/.npm/_cacache.",
        fix: "npm ci --omit=dev && npm cache clean --force, or use a multi-stage build",
    },
    CatRule {
        key: "yarn_cache",
        title: "Yarn cache in the image",
        note: "Yarn keeps package archives under its cache directory.",
        fix: "yarn cache clean, or copy only the built output via multi-stage",
    },
    CatRule {
        key: "cargo_cache",
        title: "Cargo registry/git cache in the image",
        note: "Crate sources are only needed at compile time.",
        fix: "Multi-stage build: compile in the builder, copy only the binary; reuse deps with --mount=type=cache,target=/usr/local/cargo/registry",
    },
    CatRule {
        key: "rust_target",
        title: "Rust target/ build artifacts in the image",
        note: "Incremental artifacts and intermediate objects are never needed at runtime.",
        fix: "COPY --from=builder /app/target/release/<bin> into a slim runtime stage",
    },
    CatRule {
        key: "go_cache",
        title: "Go module/build cache in the image",
        note: "Module cache and build cache are compile-time only.",
        fix: "Multi-stage build; --mount=type=cache for /go/pkg/mod and /root/.cache/go-build",
    },
    CatRule {
        key: "jvm_cache",
        title: "Gradle/Maven cache in the image",
        note: "Dependency caches are only used while building.",
        fix: "Multi-stage build; the runtime stage keeps only the JAR and a JRE",
    },
    CatRule {
        key: "node_modules",
        title: "node_modules shipped in the image",
        note: "Verify the app actually needs these at runtime: a bundled static build (vite/webpack/Next export) needs only dist/.",
        fix: "Static build: COPY --from=builder /app/dist ...  ·  Node runtime: npm ci --omit=dev and drop devDependencies",
    },
    CatRule {
        key: "docs",
        title: "Man pages, docs and info files installed",
        note: "Documentation is rarely read inside a container.",
        fix: "Debian: add path-exclude=/usr/share/man/* and /usr/share/doc/* to /etc/dpkg/dpkg.cfg.d/ (or use a slim/distroless base)",
    },
    CatRule {
        key: "locales",
        title: "Locale data installed",
        note: "Only the locale(s) you actually use are needed.",
        fix: "Remove with localepurge or dpkg path-exclude=/usr/share/locale/*; keep LANG=C.UTF-8 or your single locale",
    },
    CatRule {
        key: "headers",
        title: "C/C++ headers (/usr/include) in the image",
        note: "Headers come from *-dev packages and are link-time only.",
        fix: "Install *-dev packages in a builder stage, not in the runtime image",
    },
    CatRule {
        key: "static_libs",
        title: "Static libraries / libtool archives",
        note: ".a and .la files are link-time inputs shipped by *-dev packages.",
        fix: "Drop *-dev packages in the runtime stage; remove *.a / *.la from /usr/lib",
    },
    CatRule {
        key: "pkgconfig",
        title: "pkg-config metadata files",
        note: ".pc files belong to *-dev packages.",
        fix: "Remove together with *-dev packages in the runtime stage",
    },
    CatRule {
        key: "build_tools",
        title: "Compiler toolchain in the image",
        note: "Compilers and build tools are only needed while building.",
        fix: "Multi-stage build: compile in the builder, copy artifacts into distroless / scratch / alpine",
    },
];

fn classify_waste(path: &str) -> Option<&'static str> {
    let p = path;

    if p.starts_with("var/lib/apt/lists/") {
        return Some("apt_lists");
    }
    if p.starts_with("var/cache/apt/") {
        return Some("apt_cache");
    }
    if p.starts_with("var/cache/apk/") {
        return Some("apk_cache");
    }
    if p.starts_with("var/cache/dnf/") || p.starts_with("var/cache/yum/") {
        return Some("rpm_cache");
    }
    if p.contains("/.cache/pip/") || p.starts_with(".cache/pip/") {
        return Some("pip_cache");
    }
    if p.contains("/.npm/_cacache/") || p.starts_with("root/.npm/") {
        return Some("npm_cache");
    }
    if p.contains("/.cache/yarn/") || p.contains("/.yarn/cache/") || p.contains("share/.cache/yarn/")
    {
        return Some("yarn_cache");
    }
    if (p.contains("/.cargo/") || p.starts_with("usr/local/cargo/"))
        && (p.contains("/registry/") || p.contains("/git/"))
    {
        return Some("cargo_cache");
    }
    if p.contains("/target/debug/") || p.contains("/target/release/") {
        return Some("rust_target");
    }
    if p.contains("go/pkg/mod/") || p.contains("/.cache/go-build/") {
        return Some("go_cache");
    }
    if p.contains("/.gradle/") || p.contains("/.m2/repository/") {
        return Some("jvm_cache");
    }
    if p.contains("/node_modules/") {
        return Some("node_modules");
    }
    if p.starts_with("usr/share/doc/")
        || p.starts_with("usr/share/man/")
        || p.starts_with("usr/share/info/")
    {
        return Some("docs");
    }
    if p.starts_with("usr/share/locale/") || p.starts_with("usr/share/i18n/") {
        return Some("locales");
    }
    if p.starts_with("usr/include/") {
        return Some("headers");
    }
    if (p.starts_with("usr/lib/") || p.starts_with("usr/local/lib/") || p.starts_with("lib/"))
        && (p.ends_with(".a") || p.ends_with(".la"))
    {
        return Some("static_libs");
    }
    if p.contains("/pkgconfig/") && p.ends_with(".pc") {
        return Some("pkgconfig");
    }
    if matches!(
        p,
        "usr/bin/gcc"
            | "usr/bin/g++"
            | "usr/bin/cc"
            | "usr/bin/c++"
            | "usr/bin/make"
            | "usr/bin/cmake"
            | "usr/bin/ld"
            | "usr/bin/ld.bfd"
            | "usr/bin/ld.gold"
            | "usr/bin/clang"
            | "usr/bin/as"
            | "usr/bin/ninja"
            | "usr/bin/rustc"
            | "usr/bin/cargo"
            | "usr/local/cargo/bin/cargo"
            | "usr/local/cargo/bin/rustc"
            | "usr/local/go/bin/go"
    ) {
        return Some("build_tools");
    }
    None
}

fn waste_findings(all_files: &[FileEntry], total: u64) -> Vec<Finding> {
    struct Acc {
        size: u64,
        count: u64,
        layers: HashSet<usize>,
    }

    let mut acc: HashMap<&'static str, Acc> = HashMap::new();
    for f in all_files {
        if let Some(key) = classify_waste(&f.path) {
            let entry = acc.entry(key).or_insert_with(|| Acc {
                size: 0,
                count: 0,
                layers: HashSet::new(),
            });
            entry.size = entry.size.saturating_add(f.size);
            entry.count += 1;
            entry.layers.insert(f.layer);
        }
    }

    let mut out = Vec::new();
    for rule in CAT_RULES {
        let Some(a) = acc.get(rule.key) else { continue };
        if a.size < 512 * 1024 {
            continue;
        }
        let pct = percent(a.size, total);
        let sev = if pct >= 5.0 || a.size >= 50 * 1024 * 1024 {
            Severity::High
        } else if pct >= 1.0 || a.size >= 5 * 1024 * 1024 {
            Severity::Medium
        } else {
            Severity::Low
        };
        out.push(Finding::new(
            sev,
            rule.title,
            a.size,
            false,
            format!(
                "{} in {} file(s) across {} layer(s). {}",
                human(a.size),
                a.count,
                a.layers.len(),
                rule.note
            ),
            rule.fix,
        ));
    }
    out.sort_by(|a, b| b.savings.cmp(&a.savings));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn norms_and_dirs() {
        assert_eq!(norm_path("./abc/layer.tar"), "abc/layer.tar");
        assert_eq!(norm_path("/usr/lib/x/y.so"), "usr/lib/x/y.so");
        assert_eq!(key_dir("usr/lib/x86_64-linux-gnu/libLLVM.so.1"), "usr/lib/x86_64-linux-gnu");
        assert_eq!(key_dir("app/node_modules/foo/index.js"), "app/node_modules/foo");
        assert_eq!(key_dir("etc/hostname"), "etc");
        assert_eq!(key_dir("vmlinuz"), "(root)");
    }

    #[test]
    fn waste_rules() {
        assert_eq!(classify_waste("var/lib/apt/lists/deb.debian.org_Packages"), Some("apt_lists"));
        assert_eq!(classify_waste("usr/lib/x86_64-linux-gnu/libz.a"), Some("static_libs"));
        assert_eq!(classify_waste("usr/bin/gcc"), Some("build_tools"));
        assert_eq!(classify_waste("usr/bin/python3"), None);
        assert_eq!(classify_waste("app/src/main.rs"), None);
        assert_eq!(classify_waste("usr/local/cargo/registry/cache/x.crate"), Some("cargo_cache"));
        assert_eq!(classify_waste("usr/local/cargo/bin/cargo"), Some("build_tools"));
    }

    #[test]
    fn whiteout_tracking() {
        let mut tracked: HashMap<String, (u64, usize)> = HashMap::new();
        tracked.insert("app/a.txt".into(), (100, 0));
        tracked.insert("app/sub/b.txt".into(), (50, 0));
        tracked.insert("app2/c.txt".into(), (70, 0));
        let mut hidden = 0u64;
        apply_whiteout(&mut tracked, "app", ".wh.a.txt", &mut hidden);
        assert_eq!(hidden, 100);
        assert!(!tracked.contains_key("app/a.txt"));
        assert!(tracked.contains_key("app2/c.txt"));
        apply_whiteout(&mut tracked, "app", ".wh..wh..opq", &mut hidden);
        assert_eq!(hidden, 150);
        assert_eq!(tracked.len(), 1);
        apply_whiteout(&mut tracked, "etc", ".wh..wh.plnk", &mut hidden);
        assert_eq!(tracked.len(), 1);
    }

    #[test]
    fn os_release_through_usr_lib_symlink() {
        // Alpine 3.21+: etc/os-release is a symlink to ../usr/lib/os-release.
        let mut b = tar::Builder::new(Vec::new());
        let mut link = tar::Header::new_gnu();
        link.set_entry_type(tar::EntryType::Symlink);
        link.set_size(0);
        link.set_mode(0o777);
        link.set_cksum();
        b.append_link(&mut link, "etc/os-release", "../usr/lib/os-release")
            .unwrap();
        let body = "NAME=\"Alpine Linux\"\nPRETTY_NAME=\"Alpine Linux v3.22\"\n";
        let mut h = tar::Header::new_gnu();
        h.set_entry_type(tar::EntryType::Regular);
        h.set_size(body.len() as u64);
        h.set_mode(0o644);
        h.set_cksum();
        b.append_data(&mut h, "usr/lib/os-release", body.as_bytes())
            .unwrap();
        let bytes = b.into_inner().unwrap();
        let la = analyze_layer(Cursor::new(bytes)).unwrap();
        assert_eq!(la.os_name.as_deref(), Some("Alpine Linux v3.22"));
    }
}
