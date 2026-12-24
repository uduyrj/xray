//! Pure data model shared between analyzers, worker threads and the UI.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Severity {
    High,
    Medium,
    Low,
    Info,
}

#[derive(Clone)]
pub struct Finding {
    pub severity: Severity,
    pub title: String,
    /// Bytes that could be reclaimed. Exact unless `estimated` is true.
    pub savings: u64,
    pub estimated: bool,
    pub detail: String,
    pub fix: String,
}

impl Finding {
    pub fn new(
        severity: Severity,
        title: impl Into<String>,
        savings: u64,
        estimated: bool,
        detail: impl Into<String>,
        fix: impl Into<String>,
    ) -> Self {
        Self {
            severity,
            title: title.into(),
            savings,
            estimated,
            detail: detail.into(),
            fix: fix.into(),
        }
    }
}

#[derive(Clone)]
pub struct LayerInfo {
    /// 1-based layer number.
    pub index: usize,
    pub id: String,
    /// Sum of regular file content bytes in this layer.
    pub size: u64,
    /// Size of the layer blob inside the archive (compressed for gzip layers).
    pub compressed: u64,
    pub created_by: String,
    pub files: u64,
    pub top_dirs: Vec<(String, u64)>,
}

#[derive(Clone)]
pub struct FileEntry {
    /// Rootfs-relative path without leading slash.
    pub path: String,
    pub size: u64,
    /// 1-based layer number where the file was last written.
    pub layer: usize,
}

#[derive(Clone)]
pub struct DirEntry {
    pub path: String,
    pub size: u64,
}

#[derive(Clone)]
pub struct ImageReport {
    pub name: String,
    pub os_arch: String,
    pub os_name: String,
    pub cmd: String,
    pub working_dir: String,
    pub user: String,
    pub env_count: usize,
    /// Sum of uncompressed file content across all layers.
    pub total: u64,
    pub compressed_total: u64,
    /// Bytes in earlier layers that are overwritten or whiteouted by later layers.
    pub hidden_waste: u64,
    pub layers: Vec<LayerInfo>,
    pub top_files: Vec<FileEntry>,
    pub top_dirs: Vec<DirEntry>,
    pub total_files: u64,
    pub findings: Vec<Finding>,
    pub notes: Vec<String>,
}

#[derive(Clone)]
pub struct SectionInfo {
    pub name: String,
    pub size: u64,
    pub category: &'static str,
}

#[derive(Clone)]
pub struct BinaryReport {
    pub path: String,
    pub file_size: u64,
    pub format: String,
    pub arch: String,
    pub bits: u8,
    pub kind: String,
    pub entry: u64,
    pub interpreter: Option<String>,
    pub soname: Option<String>,
    pub runtime: String,
    pub sections: Vec<SectionInfo>,
    /// Aggregated on-disk bytes per category, fixed order, zero-sized categories omitted.
    pub categories: Vec<(&'static str, u64)>,
    /// Bytes not covered by any section: headers, padding, overlays.
    pub unaccounted: u64,
    pub libraries: Vec<String>,
    pub findings: Vec<Finding>,
    pub notes: Vec<String>,
}
