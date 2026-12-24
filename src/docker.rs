//! Docker Engine API access via bollard. Everything here is blocking and must run on a worker thread.

use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{anyhow, Context, Result};
use bollard::query_parameters::{ExportImageOptions, ListImagesOptionsBuilder};
use bollard::Docker;
use futures_util::TryStreamExt;

use crate::fmt::short_id;

#[derive(Clone)]
pub struct ImageRow {
    pub id: String,
    pub name: String,
    pub size: u64,
    pub created: i64,
    pub containers: i64,
}

fn runtime() -> Result<tokio::runtime::Runtime> {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .context("failed to start a tokio runtime for Docker calls")
}

pub fn list_images() -> Result<Vec<ImageRow>> {
    runtime()?.block_on(list_images_async())
}

async fn list_images_async() -> Result<Vec<ImageRow>> {
    let docker = connect().await?;
    let opts = ListImagesOptionsBuilder::default().all(false).build();
    let items = docker
        .list_images(Some(opts))
        .await
        .context("docker: list images failed")?;

    let mut rows: Vec<ImageRow> = items
        .into_iter()
        .map(|img| {
            let name = img
                .repo_tags
                .iter()
                .find(|t| !t.is_empty() && !t.contains("<none>"))
                .cloned()
                .or_else(|| img.repo_digests.iter().find(|d| !d.is_empty()).cloned())
                .unwrap_or_else(|| format!("<{}>", short_id(&img.id)));
            ImageRow {
                id: img.id,
                name,
                size: img.size.max(0) as u64,
                created: img.created,
                containers: img.containers,
            }
        })
        .collect();
    rows.sort_by(|a, b| b.created.cmp(&a.created));
    Ok(rows)
}

async fn connect() -> Result<Docker> {
    let docker = Docker::connect_with_local_defaults()
        .with_context(|| "cannot reach the Docker daemon (is Docker running?)".to_string())?;
    match tokio::time::timeout(std::time::Duration::from_secs(5), docker.ping()).await {
        Ok(Ok(_)) => Ok(docker),
        Ok(Err(e)) => Err(anyhow!("Docker daemon did not answer ping: {e}")),
        Err(_) => Err(anyhow!("Docker daemon ping timed out after 5s")),
    }
}

/// Exports an image (`docker save`) into a temp tar file and returns its path.
pub fn export_image_to_temp(image: &str) -> Result<PathBuf> {
    runtime()?.block_on(export_image_async(image))
}

async fn export_image_async(image: &str) -> Result<PathBuf> {
    let docker = connect().await?;
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let path = std::env::temp_dir().join(format!("xray-{}-{}.tar", std::process::id(), nanos));
    let file = File::create(&path).with_context(|| format!("cannot create {}", path.display()))?;
    let mut writer = BufWriter::new(file);

    // export_image returns `impl Stream` (not Unpin) — box it before polling.
    let mut stream = Box::pin(docker.export_image(image, None::<ExportImageOptions>));
    let mut bytes: u64 = 0;
    loop {
        match stream.try_next().await {
            Ok(Some(chunk)) => {
                writer
                    .write_all(&chunk)
                    .with_context(|| "failed writing image archive to disk".to_string())?;
                bytes += chunk.len() as u64;
            }
            Ok(None) => break,
            Err(e) => {
                drop(writer);
                let _ = std::fs::remove_file(&path);
                return Err(anyhow!("docker export failed for {image}: {e}"));
            }
        }
    }
    writer
        .flush()
        .with_context(|| "failed flushing image archive".to_string())?;
    drop(writer);

    if bytes == 0 {
        let _ = std::fs::remove_file(&path);
        return Err(anyhow!("docker returned an empty archive for {image}"));
    }
    Ok(path)
}
