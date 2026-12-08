//! MLTD asset handling.

use std::borrow::Cow;
use std::fmt::{Display, Formatter};
use std::str::FromStr;

#[cfg(feature = "download")]
use {
    crate::error::Result,
    crate::net::{Error as NetworkError, MatsuriApiClient},
    crate::util::{Progress, ProgressReadAdapter},
    futures_util::TryStreamExt,
    reqwest::header::HeaderMap,
    std::io::{self, Cursor},
    std::sync::LazyLock,
    tokio_util::compat::FuturesAsyncReadCompatExt,
};
#[cfg(all(feature = "download", not(target_family = "wasm")))]
use {
    std::path::{Path, PathBuf},
    tokio::fs::File,
    tokio::io::{AsyncWriteExt, BufWriter},
};

use crate::Error;
use crate::error::Repr;
use crate::net::AssetVersion;

/// Base URL of MLTD asset server.
pub const ASSET_URL_BASE: &str = "https://td-assets.bn765.com";

/// Unity version of MLTD game client.
pub const UNITY_VERSION: &str = "2020.3.32f1";

/// Information of an MLTD asset.
#[derive(Debug, Clone)]
pub struct AssetInfo {
    /// Asset filename
    pub filename: String,

    /// Platform variant
    pub platform: Platform,

    /// Asset version
    pub version: AssetVersion,
}

#[cfg(feature = "download")]
impl AssetInfo {
    /// Gets the [`AssetInfo`] of the specified `platform` from matsurihi.me.
    ///
    /// If `version` is `None`, the latest asset version is used.
    ///
    /// # Errors
    ///
    /// - [`crate::ErrorKind::Network`]: if it cannot send request.
    ///
    /// # Example
    ///
    /// ```no_run
    /// use mltd::asset::{AssetInfo, Platform};
    ///
    /// tokio_test::block_on(async {
    ///     let latest = AssetInfo::manifest(Platform::Android, None).await.unwrap();
    ///     println!("latest manifest: {}", latest.filename);
    ///
    ///     let v1 = AssetInfo::manifest(Platform::IOS, Some(1)).await.unwrap();
    ///     assert_eq!(v1.version.version, 1);
    /// });
    /// ```
    pub async fn manifest(platform: Platform, version: Option<u64>) -> Result<Self> {
        let client = MatsuriApiClient::new();
        let version = match version {
            Some(v) => client.get_asset_version(v).await,
            None => client.latest_asset_version().await,
        }?;

        Ok(Self { filename: version.manifest_filename.clone(), platform, version })
    }

    fn to_url(&self) -> reqwest::Url {
        reqwest::Url::parse(&format!(
            "{}/{}/production/2018/{}/{}",
            ASSET_URL_BASE, self.version.version, self.platform, self.filename
        ))
        .unwrap()
    }
}

/// An asset from MLTD asset server.
pub struct Asset<'data> {
    /// Asset data
    pub data: Cow<'data, [u8]>,

    /// Asset info
    pub info: AssetInfo,
}

#[cfg(feature = "download")]
impl Asset<'_> {
    /// Send download request to MLTD asset server and returns the response.
    ///
    /// This will send GET request to MLTD asset server according to `asset_info`,
    /// with the headers set in the game client.
    ///
    /// # Errors
    ///
    /// - [`crate::ErrorKind::Network`]: if it cannot send request to MLTD asset server.
    async fn send_request(asset_info: &AssetInfo) -> Result<reqwest::Response> {
        static CLIENT: LazyLock<reqwest::Client> = LazyLock::new(reqwest::Client::new);

        let mut headers = HeaderMap::new();
        headers.insert(
            "X-Unity-Version",
            UNITY_VERSION.parse().expect("unity version should be valid"),
        );
        headers.insert(
            "User-Agent",
            asset_info.platform.user_agent().parse().expect("user agent should be valid"),
        );

        let url = asset_info.to_url();
        tracing::debug!(%url, platform = ?asset_info.platform, "requesting asset");
        let res = CLIENT
            .get(url.clone())
            .headers(headers)
            .send()
            .await
            .map_err(|e| NetworkError::request(url.clone(), Some(e)))?;

        tracing::trace!(%url, status = %res.status(), length = ?res.content_length(), "got response");
        if !res.status().is_success() {
            return Err(NetworkError::status(url, res.status().as_u16()).into());
        }

        Ok(res)
    }

    /// Download the specified asset from MLTD asset server.
    ///
    /// This will send GET request to MLTD asset server according to `asset_info`.
    /// An optional `progress` receiver can be specified to track the download progress.
    ///
    /// # Errors
    ///
    /// - [`crate::ErrorKind::Io`]: if it cannot write the downloaded data to file.
    /// - [`crate::ErrorKind::Network`]: if it cannot send request to MLTD asset server.
    ///
    /// # Example
    ///
    /// ```no_run
    /// use mltd::asset::{Asset, AssetInfo, Platform};
    /// use mltd::net::MatsuriApiClient;
    ///
    /// tokio_test::block_on(async {
    ///     let asset_version = MatsuriApiClient::new().latest_asset_version().await.unwrap();
    ///     let asset_info = AssetInfo {
    ///         filename: asset_version.manifest_filename.clone(),
    ///         platform: Platform::Android,
    ///         version: asset_version,
    ///     };
    ///
    ///     let asset = Asset::download(asset_info, None).await.unwrap();
    ///     println!("asset size: {}", asset.data.len());
    /// });
    /// ```
    pub async fn download(
        asset_info: AssetInfo,
        mut progress: Option<&mut dyn Progress>,
    ) -> Result<Self> {
        let res = Self::send_request(&asset_info).await?;

        if let Some(progress) = progress.as_deref_mut() {
            progress.set_length(res.content_length().unwrap_or(0));
        }

        tracing::debug!(filename = asset_info.filename, "download to buf");

        let stream_reader = res.bytes_stream().map_err(io::Error::other).into_async_read().compat();

        let mut stream_reader = ProgressReadAdapter::new(stream_reader, progress);

        let mut buf = Cursor::new(Vec::new());
        tokio::io::copy(&mut stream_reader, &mut buf)
            .await
            .map_err(|e| Repr::io("download asset", None, e))?;
        tracing::debug!(filename = asset_info.filename, bytes = buf.get_ref().len(), "downloaded");

        Ok(Self { data: Cow::from(buf.into_inner()), info: asset_info })
    }

    /// Download the specified asset from MLTD asset server and write it to disk.
    ///
    /// If `output` is not specified, it will be default to `asset_info.filename`.
    /// An optional `progress` receiver can be specified to track the download progress.
    ///
    /// # Errors
    ///
    /// - [`crate::ErrorKind::Io`]: if it cannot write the downloaded data to file.
    /// - [`crate::ErrorKind::Network`]: if it cannot send request to MLTD asset server.
    ///
    /// # Example
    ///
    /// ```no_run
    /// use std::path::Path;
    ///
    /// use mltd::asset::{Asset, AssetInfo, Platform};
    /// use mltd::net::MatsuriApiClient;
    ///
    /// tokio_test::block_on(async {
    ///     let asset_version = MatsuriApiClient::new().latest_asset_version().await.unwrap();
    ///     let asset_info = AssetInfo {
    ///         filename: asset_version.manifest_filename.clone(),
    ///         platform: Platform::Android,
    ///         version: asset_version,
    ///     };
    ///
    ///     Asset::download_to_file(&asset_info, Some(Path::new("asset.unity3d")), None).await.unwrap();
    /// });
    /// ```
    #[cfg(not(target_family = "wasm"))]
    pub async fn download_to_file(
        asset_info: &AssetInfo,
        output: Option<&Path>,
        mut progress: Option<&mut dyn Progress>,
    ) -> Result<()> {
        let output = output.unwrap_or_else(|| asset_info.filename.as_ref());

        // send the request first so that a failed request does not leave an empty file behind
        let res = Self::send_request(asset_info).await?;

        if let Some(progress) = progress.as_deref_mut() {
            progress.set_length(res.content_length().unwrap_or(0));
        }

        if let Some(parent) = output.parent().filter(|p| !p.as_os_str().is_empty()) {
            tokio::fs::create_dir_all(parent)
                .await
                .map_err(|e| Repr::io("create directory", Some(parent), e))?;
        }

        let mut part_name = output.as_os_str().to_owned();
        part_name.push(".part");
        let part_path = PathBuf::from(part_name);

        tracing::debug!(output_path = ?output, "saving asset");

        let result = async {
            let mut out = BufWriter::new(File::create(&part_path).await?);

            let stream_reader =
                res.bytes_stream().map_err(io::Error::other).into_async_read().compat();
            let mut stream_reader = ProgressReadAdapter::new(stream_reader, progress);

            tokio::io::copy(&mut stream_reader, &mut out).await?;
            out.shutdown().await?;
            drop(out);

            tokio::fs::rename(&part_path, output).await
        }
        .await;

        if let Err(e) = result {
            tracing::debug!(part_path = %part_path.display(), error = ?e, "download failed, removing partial file");
            let _ = tokio::fs::remove_file(&part_path).await;
            return Err(Repr::io("download asset to", Some(output), e).into());
        }

        Ok(())
    }
}

/// Platform variant of the manifest.
///
/// Although the game and the manifest name looks the same on both platforms,
/// their manifests are different.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Platform {
    /// Android platform
    Android,

    /// iOS platform
    IOS,
}

impl Platform {
    /// Returns the string representation of the [`Platform`].
    ///
    /// # Example
    ///
    /// ```
    /// use mltd::asset::Platform;
    ///
    /// assert_eq!(Platform::Android.as_str(), "Android");
    /// assert_eq!(Platform::IOS.as_str(), "iOS");
    /// ```
    #[must_use]
    pub const fn as_str(&self) -> &str {
        match self {
            Self::Android => "Android",
            Self::IOS => "iOS",
        }
    }

    /// Returns the `User-Agent` string of the [`Platform`] in HTTP request.
    ///
    /// # Example
    ///
    /// ```
    /// use mltd::asset::Platform;
    ///
    /// assert!(Platform::Android.user_agent().starts_with("UnityPlayer/"));
    /// assert!(Platform::IOS.user_agent().contains("CFNetwork"));
    /// ```
    #[must_use]
    pub const fn user_agent(&self) -> &str {
        match self {
            Self::Android => "UnityPlayer/2020.3.32f1 (UnityWebRequest/1.0, libcurl/7.80.0-DEV)",
            Self::IOS => "ProductName/5.2.000 CFNetwork/1333.0.4 Darwin/21.5.0",
        }
    }
}

impl Display for Platform {
    fn fmt(&self, f: &mut Formatter<'_>) -> Result<(), std::fmt::Error> {
        write!(f, "{}", self.as_str())
    }
}

impl FromStr for Platform {
    type Err = Error;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Ok(match s.to_lowercase().as_str() {
            "android" => Ok(Self::Android),
            "ios" => Ok(Self::IOS),
            s => Err(Repr::UnknownPlatform(s.to_string())),
        }?)
    }
}
