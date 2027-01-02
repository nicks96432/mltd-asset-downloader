use std::borrow::Cow;
use std::convert::Infallible;
use std::fmt::{Display, Formatter};
use std::num::NonZeroUsize;
use std::path::{Path, PathBuf};
use std::str::FromStr;

use anyhow::{Context, Result, bail};
use human_bytes::human_bytes;
use indicatif::{ProgressBar, ProgressFinish, ProgressStyle};
use mltd::assets::asset::{Asset, AssetInfo, Platform};
use mltd::assets::manifest::Manifest;
use mltd::assets::util::Progress;

/// Downloads the manifest of `version` (the latest if `None`), optionally saving the raw file.
pub async fn fetch_manifest(
    version: Option<u64>,
    platform: Platform,
    save_path: Option<&Path>,
) -> Result<(Manifest, AssetInfo)> {
    let manifest_info = AssetInfo::manifest(platform, version).await?;

    let asset = Asset::download(manifest_info.clone(), None).await?;
    let raw = save_path.is_some().then(|| asset.data.clone());
    let manifest: Manifest = asset.try_into()?;

    if let (Some(path), Some(raw)) = (save_path, raw) {
        if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
            tokio::fs::create_dir_all(parent)
                .await
                .with_context(|| format!("cannot create directory {}", parent.display()))?;
        }
        tracing::debug!(output = %path.display(), "saving manifest");
        tokio::fs::write(path, &raw)
            .await
            .with_context(|| format!("cannot save manifest to {}", path.display()))?;
    }

    tracing::info!(
        version = manifest_info.version.version,
        "downloaded manifest, total asset size {}",
        format_size(manifest.asset_size())
    );

    Ok((manifest, manifest_info))
}

#[inline]
pub fn format_size(bytes: u64) -> String {
    #[allow(clippy::cast_precision_loss)]
    human_bytes(bytes as f64)
}

/// A manifest given on the command line, either an asset version or a manifest file.
///
/// A plain number is treated as a version, use `./` to refer to a file.
#[derive(Debug, Clone)]
pub enum ManifestSource {
    Version(u64),
    Path(PathBuf),
}

impl ManifestSource {
    /// Loads the manifest, downloading it if it is a version.
    pub(crate) async fn load(&self, platform: Option<Platform>) -> Result<Manifest> {
        match self {
            Self::Version(version) => match platform {
                Some(platform) => Ok(fetch_manifest(Some(*version), platform, None).await?.0),
                None => bail!("platform is required to download manifest of version {version}"),
            },
            Self::Path(path) => {
                let buf = tokio::fs::read(path)
                    .await
                    .with_context(|| format!("cannot read manifest {}", path.display()))?;

                Ok(Manifest::from_slice(&buf)?)
            }
        }
    }
}

impl FromStr for ManifestSource {
    type Err = Infallible;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Ok(s.parse().map_or_else(|_| Self::Path(PathBuf::from(s)), Self::Version))
    }
}

impl Display for ManifestSource {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Version(version) => write!(f, "version {version}"),
            Self::Path(path) => write!(f, "{}", path.display()),
        }
    }
}

/// Escapes the control characters of `text`, so that it stays in one line and cannot control the
/// terminal.
///
/// Backslashes are not escaped, because Windows paths have them.
pub fn escape_control(text: &str) -> Cow<'_, str> {
    if !text.contains(char::is_control) {
        return Cow::Borrowed(text);
    }

    let mut escaped = String::with_capacity(text.len() + 1);
    for c in text.chars() {
        if c.is_control() {
            escaped.extend(c.escape_default());
        } else {
            escaped.push(c);
        }
    }

    Cow::Owned(escaped)
}

/// Reports the progress of a transfer to a [`ProgressBar`].
pub struct BarProgress<'a>(pub &'a ProgressBar);

impl Progress for BarProgress<'_> {
    fn set_length(&mut self, len: u64) {
        self.0.set_length(len);
    }

    fn advance(&mut self, delta: u64) {
        self.0.inc(delta);
    }
}

/// Gets the default number of parallel tasks, which is the number of CPUs.
pub fn default_parallel() -> NonZeroUsize {
    std::thread::available_parallelism().unwrap_or(NonZeroUsize::MIN)
}

/// Expands the glob `patterns` to the files they match, and warns about the other matches.
///
/// # Errors
///
/// This function fails if a pattern is invalid or matches no file.
pub fn glob_files(patterns: &[String]) -> Result<Vec<PathBuf>> {
    let mut files = Vec::new();

    for pattern in patterns {
        if Path::new(pattern).is_file() {
            files.push(PathBuf::from(pattern));
            continue;
        }

        let paths =
            glob::glob(pattern).with_context(|| format!("invalid glob pattern `{pattern}`"))?;
        let count = files.len();
        for path in paths {
            match path {
                Ok(path) if path.is_file() => files.push(path),
                Ok(path) => {
                    tracing::warn!(input = %path.display(), "input path is not a file");
                }
                Err(e) => tracing::warn!(
                    error = &e as &dyn std::error::Error,
                    "failed to read directory entry"
                ),
            }
        }

        if files.len() == count {
            bail!("no file matches `{pattern}`");
        }
    }

    Ok(files)
}

#[inline]
pub fn create_progress_bar() -> ProgressBar {
    let template = "{msg:<60} {bytes:>12} {binary_bytes_per_sec:>12} {eta:>3} [{wide_bar:.cyan/blue}] {percent:>3}%";

    ProgressBar::new(0).with_finish(ProgressFinish::Abandon).with_style(
        ProgressStyle::with_template(template).expect("invalid template").progress_chars("##-"),
    )
}
