//! Worker threads: all blocking I/O (Docker, tar parsing, binary reading) happens here.

use std::path::PathBuf;
use std::sync::mpsc::Sender;
use std::thread;

use crate::model::{BinaryReport, ImageReport};
use crate::{binary_analyzer, docker, image_analyzer};

pub enum Job {
    ListImages,
    AnalyzeImage { target: String },
    AnalyzeBinary { path: PathBuf },
}

pub enum Msg {
    Images(Vec<docker::ImageRow>),
    Image(ImageReport),
    Binary(BinaryReport),
    Error { job: JobKind, message: String },
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum JobKind {
    List,
    Image,
    Binary,
}

impl Job {
    pub fn kind(&self) -> JobKind {
        match self {
            Job::ListImages => JobKind::List,
            Job::AnalyzeImage { .. } => JobKind::Image,
            Job::AnalyzeBinary { .. } => JobKind::Binary,
        }
    }
}

pub fn spawn(tx: Sender<Msg>, job: Job) {
    thread::spawn(move || {
        let kind = job.kind();
        let msg = match run(job) {
            Ok(m) => m,
            Err(e) => Msg::Error {
                job: kind,
                message: format!("{e:#}"),
            },
        };
        let _ = tx.send(msg);
    });
}

fn run(job: Job) -> anyhow::Result<Msg> {
    match job {
        Job::ListImages => Ok(Msg::Images(docker::list_images()?)),
        Job::AnalyzeImage { target } => {
            let path = PathBuf::from(&target);
            // Registry refs (ghcr.io/acme/app:1) contain '/', so only explicit file shapes
            // count as paths: *.tar(.gz), ./relative, /abs, C:\abs, or anything containing '\'.
            let looks_like_path = path.is_file()
                || target.ends_with(".tar")
                || target.ends_with(".tar.gz")
                || target.ends_with(".tgz")
                || target.starts_with('.')
                || target.starts_with('/')
                || target.contains('\\')
                || target.as_bytes().get(1) == Some(&b':');
            if looks_like_path {
                if !path.is_file() {
                    anyhow::bail!("file not found: {target}");
                }
                // Offline mode: the user pointed at a `docker save` / OCI tar.
                Ok(Msg::Image(image_analyzer::analyze_save_tar(&path, &target)?))
            } else {
                // Online mode: export straight from the Docker daemon.
                let tmp = docker::export_image_to_temp(&target)?;
                let res = image_analyzer::analyze_save_tar(&tmp, &target);
                let _ = std::fs::remove_file(&tmp);
                Ok(Msg::Image(res?))
            }
        }
        Job::AnalyzeBinary { path } => {
            let report = binary_analyzer::analyze_file(&path)?;
            Ok(Msg::Binary(report))
        }
    }
}
