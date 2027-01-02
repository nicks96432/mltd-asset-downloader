//! Unpacks the assets in Unity asset bundles to files.
//!
//! Every object in a bundle that is of one of the [`Options::classes`] is written to the path it had
//! before bundled, under the output directory:
//!
//! - text assets are written as is, with the `.bytes` extension removed
//! - textures are written as images, with the puzzles solved, and empty textures are skipped
//!
//! If different images or texts have the same path, the name of the bundle is added to their file
//! names. Audio assets keep their file names, and the last one replaces the others.
//!
//! The following steps are also done, unless they are disabled by the options:
//!
//! - encrypted text assets are decrypted, unless [`Options::decrypt_text`] is `false`
//! - with the `ffmpeg` feature, audio assets are decoded after all the files of the bundle are
//!   written, unless the option `decode_audio` is `false`

mod class;
mod output;
mod text;
mod texture;

use std::any::Any;
use std::borrow::Cow;
use std::collections::BTreeSet;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};

use image::ImageFormat;
#[cfg(feature = "ffmpeg")]
pub use mltd_decode::audio::{AudioOptions, decode as decode_audio};
use mltd_unity::compose::{StripGroups, strip_groups};
use mltd_unity::{Bundle, Class, Extractor, Object, Script, Sprite};
use mltd_util::{safe_join, sanitize_file_name, sanitize_path};

pub use self::class::AssetClass;
use self::class::select;
use self::output::{BundleOutputs, Outputs};
use crate::error::{Error, Repr, Result};

/// Options of the unpacking.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct Options {
    /// The output directory.
    pub output: PathBuf,

    /// The classes of the assets to unpack, which are [`AssetClass::DEFAULT`] by default.
    ///
    /// The other objects are skipped.
    pub classes: BTreeSet<AssetClass>,

    /// Format of the output images.
    pub image_format: ImageFormat,

    /// Whether to decrypt the encrypted text assets.
    ///
    /// If it is `false`, texts are written as is.
    pub decrypt_text: bool,

    /// Whether to decode the audio assets.
    ///
    /// If it is `false`, audios are written as is.
    #[cfg(feature = "ffmpeg")]
    pub decode_audio: bool,

    /// Options of the audio output.
    #[cfg(feature = "ffmpeg")]
    pub audio: AudioOptions,
}

impl Options {
    /// Creates options that write the default classes to `output` with the default formats.
    ///
    /// # Example
    ///
    /// ```
    /// use std::collections::BTreeSet;
    ///
    /// use image::ImageFormat;
    /// use mltd::pipeline::{AssetClass, Options};
    ///
    /// let mut options = Options::new("output");
    /// assert_eq!(options.image_format, ImageFormat::Png);
    ///
    /// options.image_format = ImageFormat::WebP;
    /// options.classes = BTreeSet::from([AssetClass::Texture2D]);
    /// ```
    #[must_use]
    pub fn new(output: impl Into<PathBuf>) -> Self {
        Self {
            output: output.into(),
            classes: AssetClass::DEFAULT.iter().copied().collect(),
            image_format: ImageFormat::Png,
            decrypt_text: true,
            #[cfg(feature = "ffmpeg")]
            decode_audio: true,
            #[cfg(feature = "ffmpeg")]
            audio: AudioOptions::default(),
        }
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Gets the message of a panic from its payload.
fn panic_message(payload: &(dyn Any + Send)) -> String {
    payload
        .downcast_ref::<String>()
        .cloned()
        .or_else(|| payload.downcast_ref::<&str>().map(|&message| message.to_owned()))
        .unwrap_or_else(|| "unknown panic".to_owned())
}

/// Runs `f`, and returns an error if it panics.
///
/// Malformed bundles can cause a panic in the parser.
fn catch_panic<T>(f: impl FnOnce() -> Result<T>) -> Result<T> {
    catch_unwind(AssertUnwindSafe(f))
        .unwrap_or_else(|payload| Err(Repr::Panicked(panic_message(payload.as_ref())).into()))
}

/// An object that [`list_objects`] found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListedObject {
    /// The object.
    pub object: Object,

    /// The script of a [`Class::MonoBehaviour`].
    ///
    /// It is [`None`] for the other classes, and if the script is not in the bundle or cannot be read.
    pub script: Option<Script>,
}

/// Lists the objects in a single .unity3d file that are of one of the `classes`, or all the objects
/// if `classes` is [`None`].
///
/// # Errors
///
/// This method fails in these conditions:
///
/// - The file cannot be loaded.
/// - The file is malformed and the parser panics.
/// - An object must be read to know if it is of one of the `classes`, and it cannot be read.
///
/// # Example
///
/// ```
/// use std::path::Path;
///
/// use mltd::pipeline::list_objects;
/// use mltd::unity::RabexExtractor;
///
/// let path = Path::new("../../tests/test_text.unity3d");
/// for listed in list_objects(&mut RabexExtractor::new(), path, None).unwrap() {
///     println!("{} {}", listed.object.class, listed.object.name);
/// }
/// ```
pub fn list_objects<E>(
    extractor: &mut E,
    path: &Path,
    classes: Option<&BTreeSet<AssetClass>>,
) -> Result<Vec<ListedObject>>
where
    E: Extractor,
{
    // the files are read in parallel, so the span tells which file a message is about
    let span = tracing::info_span!("list_objects", bundle = %path.display());
    let _entered = span.enter();

    catch_panic(|| {
        let bundle = extractor.load(path)?;

        let mut listed = Vec::new();
        for object in bundle.objects() {
            if let Some(classes) = classes
                && select(classes, &bundle, object)?.is_none()
            {
                continue;
            }
            listed.push(ListedObject {
                object: object.clone(),
                script: read_script(&bundle, object),
            });
        }

        Ok(listed)
    })
}

/// Gets the script of `object` if it is a [`Class::MonoBehaviour`] and its script can be read.
fn read_script(bundle: &impl Bundle, object: &Object) -> Option<Script> {
    if object.class != Class::MonoBehaviour {
        return None;
    }

    let path_id = object.path_id;
    match catch_panic(|| Ok(bundle.script(object)?)) {
        Ok(Some(script)) => Some(script),
        Ok(None) => {
            tracing::debug!(name = object.name, path_id, "the script is not in the bundle");
            None
        }
        Err(e) => {
            tracing::debug!(
                name = object.name,
                path_id,
                error = &e as &dyn std::error::Error,
                "failed to read script"
            );
            None
        }
    }
}

/// Unpacks the files with the given extractors, each of them handles one file at a time.
///
/// Returns the files that failed to unpack, with the reasons.
///
/// # Example
///
/// ```no_run
/// use std::path::PathBuf;
///
/// use mltd::pipeline::{Options, unpack_all};
/// use mltd::unity::RabexExtractor;
///
/// let files = vec![PathBuf::from("a.unity3d"), PathBuf::from("b.unity3d")];
///
/// // two workers, each of them unpacks one file at a time
/// let failures = unpack_all(RabexExtractor::pool(2), files.into_iter(), &Options::new("output"));
/// for (path, error) in failures {
///     eprintln!("{}: {error}", path.display());
/// }
/// ```
pub fn unpack_all<E>(
    extractors: Vec<E>,
    files: impl Iterator<Item = PathBuf> + Send,
    options: &Options,
) -> Vec<(PathBuf, Error)>
where
    E: Extractor + Send,
{
    tracing::info!(workers = extractors.len(), "unpacking files");

    let files = Mutex::new(files);
    let failures = Mutex::new(Vec::new());
    let outputs = Outputs::default();

    std::thread::scope(|scope| {
        for mut extractor in extractors {
            let (files, failures, outputs) = (&files, &failures, &outputs);

            scope.spawn(move || {
                loop {
                    let next = lock(files).next();
                    let Some(path) = next else { break };

                    let result =
                        catch_panic(|| unpack_file_to(outputs, &mut extractor, &path, options));
                    if let Err(e) = result {
                        tracing::warn!(input = %path.display(), error = &e as &dyn std::error::Error, "failed to unpack file");
                        lock(failures).push((path, e));
                    }
                }
            });
        }
    });

    let failures = failures.into_inner().unwrap_or_else(PoisonError::into_inner);
    tracing::info!(failed = failures.len(), "finished unpacking files");

    failures
}

/// Unpacks a single .unity3d file.
///
/// # Errors
///
/// This method fails if the file cannot be loaded, or any of the assets cannot be unpacked. The
/// other assets are still unpacked if one of them fails.
///
/// # Example
///
/// ```no_run
/// use std::path::Path;
///
/// use mltd::pipeline::{Options, unpack_file};
/// use mltd::unity::RabexExtractor;
///
/// let mut extractor = RabexExtractor::new();
/// unpack_file(&mut extractor, Path::new("a.unity3d"), &Options::new("output")).unwrap();
/// ```
pub fn unpack_file<E>(extractor: &mut E, path: &Path, options: &Options) -> Result<()>
where
    E: Extractor,
{
    unpack_file_to(&Outputs::default(), extractor, path, options)
}

/// Same as [`unpack_file`], but `outputs` has the files that were already written in this run.
fn unpack_file_to<E>(
    outputs: &Outputs,
    extractor: &mut E,
    path: &Path,
    options: &Options,
) -> Result<()>
where
    E: Extractor,
{
    // the files are unpacked in parallel, so the span tells which file a message is about
    let span = tracing::info_span!("unpack_file", bundle = %path.display());
    let _entered = span.enter();

    tracing::debug!("loading file");
    let bundle = extractor.load(path)?;

    let bundle_name = path.file_stem().unwrap_or_default().to_string_lossy();
    let outputs = outputs.for_bundle(&bundle_name);
    let mut audio_paths = BTreeSet::new();
    let mut first_error = None;
    // only the textures use the strips and the sprites
    let (strips, sprites) = if options.classes.contains(&AssetClass::Texture2D) {
        (strip_groups(&bundle), read_sprites(&bundle, &mut first_error))
    } else {
        (StripGroups::new(), Vec::new())
    };
    tracing::debug!(objects = bundle.objects().len(), strip_groups = strips.len(), "loaded file");

    for object in bundle.objects() {
        let result = catch_panic(|| {
            let Some(class) = select(&options.classes, &bundle, object)? else {
                tracing::debug!(name = object.name, class = %object.class, "skipping object");
                return Ok(None);
            };

            unpack_object(outputs, &bundle, object, class, options, &strips, &sprites)
        });
        match result {
            Ok(audio_path) => audio_paths.extend(audio_path),
            Err(e) => {
                tracing::warn!(name = object.name, class = %object.class, error = &e as &dyn std::error::Error, "failed to unpack asset");
                first_error.get_or_insert(e);
            }
        }
    }

    tracing::debug!(count = audio_paths.len(), "found audio files");

    // unload the file before the time-consuming audio decoding
    drop(bundle);

    // we should handle audio files after all of them are unpacked because some files may
    // contain informations (Ex: filename) about others
    #[cfg(feature = "ffmpeg")]
    if options.decode_audio {
        for audio_path in audio_paths {
            let result = catch_panic(|| {
                let output_dir = audio_path
                    .parent()
                    .ok_or_else(|| Repr::UnsafePath(audio_path.display().to_string()))?;
                Ok(decode_audio(&audio_path, output_dir, &options.audio)?)
            });

            if let Err(e) = result {
                tracing::warn!(input = %audio_path.display(), error = &e as &dyn std::error::Error, "failed to decode audio");
                first_error.get_or_insert(e);
            }
        }
    }

    first_error.map_or(Ok(()), Err)
}

/// Reads the sprites of the bundle, if it has textures that they can belong to.
///
/// Sprites that cannot be read are skipped, so that the textures are still unpacked. The first
/// error is stored in `first_error`.
fn read_sprites<'a>(
    bundle: &'a impl Bundle,
    first_error: &mut Option<Error>,
) -> Vec<(&'a Object, Sprite)> {
    if !bundle.objects().iter().any(|o| o.class == Class::Texture2D) {
        return Vec::new();
    }

    let mut sprites = Vec::new();
    for object in bundle.objects().iter().filter(|o| o.class == Class::Sprite) {
        match catch_panic(|| Ok(bundle.sprite(object)?)) {
            Ok(sprite) => sprites.push((object, sprite)),
            Err(e) => {
                tracing::warn!(
                    name = object.name,
                    error = &e as &dyn std::error::Error,
                    "failed to read sprite"
                );
                first_error.get_or_insert(e);
            }
        }
    }

    sprites
}

/// Gets the path of the output file of `object`, relative to the output directory.
///
/// It is the original path. If the bundle does not record it, the path is made from the class and the
/// name.
fn relative_path(object: &Object) -> Cow<'_, str> {
    if let Some(path) = &object.orig_path {
        return Cow::Borrowed(path);
    }

    let class = sanitize_file_name(object.class.name());
    let name = sanitize_path(&object.name);
    // the `.bytes` extension of text assets is removed later
    let extension = if object.class == Class::TextAsset { ".bytes" } else { "" };
    let path = format!("assets/{class}/{name}{extension}");
    tracing::debug!(name = object.name, %class, output = path, "asset has no original path");

    Cow::Owned(path)
}

/// Unpacks an object of the bundle, which is selected by `class`.
///
/// Returns the output path if it's an audio file.
fn unpack_object(
    outputs: BundleOutputs<'_>,
    bundle: &impl Bundle,
    object: &Object,
    class: AssetClass,
    options: &Options,
    strips: &StripGroups<'_>,
    sprites: &[(&Object, Sprite)],
) -> Result<Option<PathBuf>> {
    let relative_path = relative_path(object);

    tracing::trace!(
        name = object.name,
        class = %object.class,
        path_id = object.path_id,
        orig_path = object.orig_path,
        "unpacking object"
    );
    let output_path = safe_join(&options.output, &relative_path)
        .ok_or_else(|| Repr::UnsafePath(relative_path.to_string()))?;
    let output_dir =
        output_path.parent().ok_or_else(|| Repr::UnsafePath(relative_path.to_string()))?;

    std::fs::create_dir_all(output_dir)
        .map_err(|e| Repr::io("create directory", Some(output_dir), e))?;

    let format = options.image_format;
    match class {
        AssetClass::TextAsset => {
            text::extract(bundle, object, &output_path, options.decrypt_text, outputs)
        }
        AssetClass::Texture2D => {
            texture::extract(bundle, object, output_dir, format, strips, sprites, outputs)?;
            Ok(None)
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;
    use std::path::Path;

    use image::DynamicImage;
    use mltd_unity::{Bundle, Class, Error, Extractor, Object, RabexExtractor, Script, Sprite};

    use super::{AssetClass, Options, list_objects, relative_path, unpack_all, unpack_file};
    use crate::{ErrorKind, init_test_logger};

    type Result<T> = std::result::Result<T, Error>;

    /// An extractor whose bundles have the sprites `bad` and `panic`, the texture `panic`, and a
    /// texture with the given name. The objects `bad` and `panic` cannot be read.
    ///
    /// It panics if the name of the file is `panic`. The bundles have only the last texture if the
    /// name of the file is `image`, and only scripts if it is `scripts`.
    struct FakeExtractor(&'static str);

    struct FakeBundle(Vec<Object>);

    impl Extractor for FakeExtractor {
        type Bundle<'a> = FakeBundle;

        fn load(&mut self, path: &Path) -> Result<FakeBundle> {
            assert!(!path.ends_with("panic"), "malformed bundle");

            let object = |path_id, class, name: &str| {
                let orig_path = Some("assets/image.png".to_owned());
                Object::new(0, path_id, class, name.to_owned(), orig_path)
            };
            let mut objects = vec![
                object(1, Class::Sprite, "bad"),
                object(2, Class::Sprite, "panic"),
                object(3, Class::Texture2D, "panic"),
                object(4, Class::Texture2D, self.0),
            ];
            if path.ends_with("image") {
                objects.drain(..3);
            }
            if path.ends_with("scripts") {
                objects = vec![
                    object(1, Class::MonoBehaviour, "bad"),
                    object(2, Class::MonoBehaviour, "panic"),
                    object(3, Class::MonoBehaviour, "missing"),
                ];
            }

            Ok(FakeBundle(objects))
        }
    }

    impl Bundle for FakeBundle {
        fn objects(&self) -> &[Object] {
            &self.0
        }

        fn text(&self, _: &Object) -> Result<Vec<u8>> {
            unreachable!()
        }

        fn texture(&self, object: &Object) -> Result<DynamicImage> {
            assert_ne!(object.name, "panic", "malformed texture");

            Ok(DynamicImage::new_rgb8(1, 1))
        }

        fn sprite(&self, object: &Object) -> Result<Sprite> {
            assert_ne!(object.name, "panic", "malformed sprite");

            Err(RabexExtractor::new().load_bytes(Vec::new()).err().unwrap())
        }

        fn script(&self, object: &Object) -> Result<Option<Script>> {
            assert_eq!(object.class, Class::MonoBehaviour);
            assert_ne!(object.name, "panic", "malformed script");
            if object.name == "missing" {
                return Ok(None);
            }

            Err(RabexExtractor::new().load_bytes(Vec::new()).err().unwrap())
        }
    }

    #[test]
    fn test_relative_path() {
        let object = |class, orig_path: Option<&str>| {
            Object::new(0, 1, class, "../a?/b.gtx".to_owned(), orig_path.map(str::to_owned))
        };

        for (object, expected) in [
            (object(Class::TextAsset, Some("assets/c.bytes")), "assets/c.bytes"),
            (object(Class::TextAsset, None), "assets/TextAsset/a_/b.gtx.bytes"),
            (object(Class::Texture2D, None), "assets/Texture2D/a_/b.gtx"),
        ] {
            assert_eq!(relative_path(&object), expected);
        }
    }

    #[test]
    fn test_unpack_all_continues_after_panic() {
        let dir = tempfile::tempdir().unwrap();
        let options = Options::new(dir.path());

        let files = ["panic".into(), "image".into()];
        let failures = unpack_all(vec![FakeExtractor("image")], files.into_iter(), &options);

        assert_eq!(failures.len(), 1);
        assert_eq!(failures[0].0, Path::new("panic"));
        assert!(format!("{:?}", failures[0].1).contains("malformed bundle"));
        assert!(dir.path().join("assets/image_0.png").is_file());
    }

    #[test]
    fn test_list_objects() {
        let mut extractor = FakeExtractor("image");

        let error = list_objects(&mut extractor, Path::new("panic"), None).unwrap_err();
        assert_eq!(error.kind(), ErrorKind::Panicked);
        assert!(error.to_string().contains("malformed bundle"));

        let mut names = |classes: Option<&BTreeSet<_>>| -> Vec<_> {
            let objects = list_objects(&mut extractor, Path::new("objects"), classes).unwrap();
            objects.into_iter().map(|listed| listed.object.name).collect()
        };
        assert_eq!(names(None), ["bad", "panic", "panic", "image"]);
        assert_eq!(names(Some(&BTreeSet::from([AssetClass::Texture2D]))), ["panic", "image"]);
        assert_eq!(names(Some(&BTreeSet::from([AssetClass::TextAsset]))), [""; 0]);
    }

    #[test]
    fn test_list_objects_without_scripts() {
        let mut extractor = FakeExtractor("image");

        // the objects are listed if their scripts are missing or cannot be read
        let objects = list_objects(&mut extractor, Path::new("scripts"), None).unwrap();
        let names: Vec<_> = objects.iter().map(|listed| listed.object.name.as_str()).collect();
        assert_eq!(names, ["bad", "panic", "missing"]);
        assert!(objects.iter().all(|listed| listed.script.is_none()));
    }

    #[test]
    fn test_unpack_file_continues_after_bad_objects() {
        let dir = tempfile::tempdir().unwrap();
        let options = Options::new(dir.path());

        let error = unpack_file(&mut FakeExtractor("image"), Path::new("objects"), &options);

        // the first error is returned
        assert_eq!(error.unwrap_err().kind(), ErrorKind::Unity(mltd_unity::ErrorKind::Bundle));
        assert!(dir.path().join("assets/image_0.png").is_file());
    }

    #[test]
    fn test_unpack_file_ignores_classes_that_are_not_selected() {
        let dir = tempfile::tempdir().unwrap();
        let mut options = Options::new(dir.path());
        options.classes = BTreeSet::from([AssetClass::TextAsset]);

        // the sprites and the textures that cannot be read are not used
        unpack_file(&mut FakeExtractor("image"), Path::new("objects"), &options).unwrap();

        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
    }

    #[test]
    fn test_texture_name_stays_in_output_dir() {
        let dir = tempfile::tempdir().unwrap();
        let options = Options::new(dir.path().join("out"));

        unpack_file(&mut FakeExtractor("../../escaped"), Path::new("image"), &options).unwrap();

        assert!(dir.path().join("out/assets/.._.._escaped_0.png").is_file());
        assert!(!dir.path().join("escaped_0.png").exists());
    }

    #[test]
    fn test_unpack_all_reports_failures() {
        init_test_logger();

        let dir = tempfile::tempdir().unwrap();
        let bundle = concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/test_text.unity3d");
        let files = vec![bundle.into(), dir.path().join("missing.unity3d")];

        let options = Options::new(dir.path().join("out"));
        let failures = unpack_all(RabexExtractor::pool(2), files.into_iter(), &options);

        // only the missing file fails
        assert_eq!(failures.len(), 1);
        assert_eq!(failures[0].0, dir.path().join("missing.unity3d"));
        assert_eq!(failures[0].1.kind(), ErrorKind::Unity(mltd_unity::ErrorKind::Io));
        assert!(dir.path().join("out/assets/imas/resources/textassets/zh/commu/card").is_dir());
    }
}
