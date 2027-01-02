#[cfg(windows)]
use std::borrow::Cow;
use std::ffi::{CStr, CString, c_char, c_int, c_void};
use std::path::Path;
use std::ptr::NonNull;
use std::sync::Arc;

use crate::Error;

pub struct StreamFile {
    pub(crate) inner: NonNull<vgmstream_sys::libstreamfile_t>,
}

impl StreamFile {
    /// Creates a new `libstreamfile_t`.
    ///
    /// # Errors
    ///
    /// Returns [`Error::NulByte`] if `path` contains a NUL byte, or [`Error::VgmStream`] if the
    /// file cannot be opened.
    ///
    /// # Example
    ///
    /// Initialize libvgmstream:
    ///
    /// ```no_run
    /// use vgmstream::StreamFile;
    ///
    /// let stream = StreamFile::open("path/to/file").unwrap();
    /// ```
    pub fn open<P>(path: P) -> Result<Self, Error>
    where
        P: AsRef<Path>,
    {
        let path = path.as_ref().to_string_lossy();
        #[cfg(windows)]
        let path = with_long_path_prefix(path);

        let Ok(path) = CString::new(path.as_ref()) else {
            return Err(Error::NulByte("path"));
        };
        let inner = unsafe { vgmstream_sys::libstreamfile_open_from_stdio(path.as_ptr()) };

        if inner.is_null() {
            return Err(Error::VgmStream("libstreamfile_open_from_stdio".to_string()));
        }

        Ok(Self { inner: unsafe { NonNull::new_unchecked(inner) } })
    }

    /// Creates a `libstreamfile_t` that reads `data` in memory.
    ///
    /// vgmstream cannot open any other file from this stream. If a format needs companion files,
    /// use [`Self::from_bytes_with_companions`].
    ///
    /// # Errors
    ///
    /// Returns [`Error::NulByte`] if `name` contains a NUL byte.
    ///
    /// # Example
    ///
    /// ```no_run
    /// use vgmstream::StreamFile;
    ///
    /// let data = std::fs::read("path/to/file.acb").unwrap();
    /// let stream = StreamFile::from_bytes("file.acb", data).unwrap();
    /// ```
    pub fn from_bytes(name: &str, data: impl Into<Arc<[u8]>>) -> Result<Self, Error> {
        Self::from_bytes_with_companions(name, data, std::iter::empty::<(&str, Arc<[u8]>)>())
    }

    /// Creates a `libstreamfile_t` that reads `data` in memory, and lets vgmstream open the
    /// `companions`.
    ///
    /// A companion is a name and its data. vgmstream makes the name of a companion from `name`,
    /// so a companion must have the same directory as `name`, if `name` has one. The comparison
    /// ignores the case of ASCII letters. For example, vgmstream opens these files:
    ///
    /// - For `x.awb`, it reads the stream names from `x.acb`. For `x_streamfiles.awb` and
    ///   `x_STR.awb`, it also tries `x.acb`.
    /// - For `x.acb`, it does not open an `.awb` file. It reads only the audio in the `.acb` file.
    ///
    /// # Errors
    ///
    /// Returns [`Error::NulByte`] if `name` or the name of a companion contains a NUL byte.
    ///
    /// # Example
    ///
    /// ```no_run
    /// use vgmstream::StreamFile;
    ///
    /// let acb = std::fs::read("path/to/file.acb").unwrap();
    /// let awb = std::fs::read("path/to/file.awb").unwrap();
    /// let stream =
    ///     StreamFile::from_bytes_with_companions("file.awb", awb, [("file.acb", acb)]).unwrap();
    /// ```
    pub fn from_bytes_with_companions<N, D>(
        name: &str,
        data: impl Into<Arc<[u8]>>,
        companions: impl IntoIterator<Item = (N, D)>,
    ) -> Result<Self, Error>
    where
        N: AsRef<str>,
        D: Into<Arc<[u8]>>,
    {
        let mut files = vec![MemoryFile::new(name, data.into())?];
        for (name, data) in companions {
            files.push(MemoryFile::new(name.as_ref(), data.into())?);
        }

        Ok(Self { inner: MemoryStream { files: files.into(), index: 0 }.into_libsf() })
    }

    /// Wraps the stream in a buffered one.
    ///
    /// # Errors
    ///
    /// Returns an error if vgmstream fails to create the buffered stream.
    pub fn buffered(mut self) -> Result<Self, Error> {
        let inner = unsafe { vgmstream_sys::libstreamfile_open_buffered(self.inner.as_ptr()) };
        if inner.is_null() {
            // upstream `api_libsf_cache.c` closes `ext_libsf` on buffer `calloc` failure (though
            // not on earlier `calloc` failures), so leak on those OOM paths rather than risk a
            // double-free here
            std::mem::forget(self);
            return Err(Error::VgmStream("libstreamfile_open_buffered".to_string()));
        }

        self.inner = unsafe { NonNull::new_unchecked(inner) };

        Ok(self)
    }
}

/// Makes a path of 260 characters or more absolute and adds the `\\?\` prefix to it, because the C
/// runtime on Windows cannot open it without the prefix.
#[cfg(windows)]
fn with_long_path_prefix(path: Cow<'_, str>) -> Cow<'_, str> {
    use std::path::{Component, Prefix};

    /// Maximum length of a path without the prefix in UTF-16 code units, with the NUL.
    const MAX_PATH: usize = 260;

    let Ok(absolute) = std::path::absolute(path.as_ref()) else {
        return path;
    };
    let absolute_str = absolute.to_string_lossy();
    if absolute_str.encode_utf16().count() < MAX_PATH {
        return path;
    }

    match absolute.components().next() {
        Some(Component::Prefix(prefix)) => match prefix.kind() {
            Prefix::Disk(_) => format!(r"\\?\{absolute_str}").into(),
            Prefix::UNC(..) => format!(r"\\?\UNC\{}", &absolute_str[2..]).into(),
            // the path has a prefix
            _ => path,
        },
        _ => path,
    }
}

impl Drop for StreamFile {
    fn drop(&mut self) {
        unsafe { self.inner.as_ref().close.unwrap()(self.inner.as_ptr()) };
    }
}

/// A file in memory.
struct MemoryFile {
    name: CString,
    data: Arc<[u8]>,
}

impl MemoryFile {
    fn new(name: &str, data: Arc<[u8]>) -> Result<Self, Error> {
        let name = CString::new(name).map_err(|_| Error::NulByte("name"))?;

        Ok(Self { name, data })
    }
}

/// The `user_data` of a `libstreamfile_t` made by [`StreamFile::from_bytes_with_companions`].
///
/// Each `libstreamfile_t` owns one of these. All of them share the files, which are dropped when
/// the last `libstreamfile_t` is closed.
struct MemoryStream {
    /// The files that vgmstream can open, which include this one.
    files: Arc<[MemoryFile]>,

    /// Index of this file in `files`.
    index: usize,
}

impl MemoryStream {
    fn file(&self) -> &MemoryFile {
        &self.files[self.index]
    }

    /// Finds the index of the file that vgmstream opens with `name`.
    fn find(&self, name: &CStr) -> Option<usize> {
        // vgmstream frequently opens the same file again
        if self.file().name.as_c_str() == name {
            return Some(self.index);
        }

        self.files.iter().position(|f| f.name.as_bytes().eq_ignore_ascii_case(name.to_bytes()))
    }

    fn into_libsf(self) -> NonNull<vgmstream_sys::libstreamfile_t> {
        let libsf = Box::new(vgmstream_sys::libstreamfile_t {
            user_data: Box::into_raw(Box::new(self)).cast(),
            read: Some(Self::read),
            get_size: Some(Self::get_size),
            get_name: Some(Self::get_name),
            open: Some(Self::open),
            close: Some(Self::close),
        });

        NonNull::from(Box::leak(libsf))
    }

    /// # Safety
    ///
    /// `user_data` must be the pointer made by [`Self::into_libsf`] and not closed yet.
    unsafe fn from_user_data<'a>(user_data: *mut c_void) -> &'a Self {
        // SAFETY: the caller makes sure that the pointer is from `Box::into_raw` and not freed.
        // vgmstream gets only shared references from it, so no mutable reference exists.
        unsafe { &*user_data.cast::<Self>() }
    }

    // The functions below are the callbacks of the `libstreamfile_t` made by [`Self::into_libsf`].
    // vgmstream calls them with the `user_data` of that `libstreamfile_t`, and does not call them
    // after `close`.

    /// # Safety
    ///
    /// `user_data` must be as [`Self::from_user_data`] requires. `dst` must be null or valid for
    /// writes of `length` bytes.
    unsafe extern "C" fn read(
        user_data: *mut c_void,
        dst: *mut u8,
        offset: i64,
        length: c_int,
    ) -> c_int {
        // SAFETY: the caller makes sure that `user_data` is valid
        let this = unsafe { Self::from_user_data(user_data) };
        let (Ok(offset), Ok(length)) = (usize::try_from(offset), usize::try_from(length)) else {
            return 0;
        };
        let Some(src) = this.file().data.get(offset..) else {
            return 0;
        };

        let count = length.min(src.len());
        if dst.is_null() || count == 0 {
            return 0;
        }
        // SAFETY: `src` has at least `count` bytes, and `dst` is valid for `length` bytes, which is not
        // less than `count`. `dst` is a buffer of vgmstream, so it does not overlap the file.
        unsafe { std::ptr::copy_nonoverlapping(src.as_ptr(), dst, count) };

        c_int::try_from(count).unwrap_or(0)
    }

    /// # Safety
    ///
    /// `user_data` must be as [`Self::from_user_data`] requires.
    unsafe extern "C" fn get_size(user_data: *mut c_void) -> i64 {
        // SAFETY: the caller makes sure that `user_data` is valid
        let this = unsafe { Self::from_user_data(user_data) };
        i64::try_from(this.file().data.len()).unwrap_or(i64::MAX)
    }

    /// # Safety
    ///
    /// `user_data` must be as [`Self::from_user_data`] requires. The result is valid until `close`.
    unsafe extern "C" fn get_name(user_data: *mut c_void) -> *const c_char {
        // SAFETY: the caller makes sure that `user_data` is valid
        unsafe { Self::from_user_data(user_data) }.file().name.as_ptr()
    }

    /// # Safety
    ///
    /// `user_data` must be as [`Self::from_user_data`] requires. `filename` must be null or a string
    /// that ends with NUL.
    unsafe extern "C" fn open(
        user_data: *mut c_void,
        filename: *const c_char,
    ) -> *mut vgmstream_sys::libstreamfile_t {
        // SAFETY: the caller makes sure that `user_data` is valid
        let this = unsafe { Self::from_user_data(user_data) };
        if filename.is_null() {
            return std::ptr::null_mut();
        }
        // SAFETY: `filename` is not null, and the caller makes sure that it ends with NUL
        let Some(index) = this.find(unsafe { CStr::from_ptr(filename) }) else {
            return std::ptr::null_mut();
        };

        Self { files: Arc::clone(&this.files), index }.into_libsf().as_ptr()
    }

    /// # Safety
    ///
    /// `libsf` must be null or a pointer made by [`Self::into_libsf`] that is not closed yet.
    unsafe extern "C" fn close(libsf: *mut vgmstream_sys::libstreamfile_t) {
        if libsf.is_null() {
            return;
        }

        // SAFETY: `into_libsf` leaked both boxes, and the caller makes sure that they are not freed yet
        let libsf = unsafe { Box::from_raw(libsf) };
        // SAFETY: same as above
        drop(unsafe { Box::from_raw(libsf.user_data.cast::<Self>()) });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_streamfile_from_bytes() {
        let data: Vec<_> = (0..=u8::MAX).collect();
        let sf = StreamFile::from_bytes("test.acb", data.clone()).unwrap();

        let libsf = unsafe { sf.inner.as_ref() };
        let (read, get_size, get_name, open) = (
            libsf.read.unwrap(),
            libsf.get_size.unwrap(),
            libsf.get_name.unwrap(),
            libsf.open.unwrap(),
        );

        unsafe {
            assert_eq!(get_size(libsf.user_data), data.len() as i64);
            assert_eq!(CStr::from_ptr(get_name(libsf.user_data)), c"test.acb");

            let mut buf = [0u8; 16];
            let tail = data.len() as i64 - 4;
            assert_eq!(read(libsf.user_data, buf.as_mut_ptr(), tail, 16), 4);
            assert_eq!(buf[..4], data[data.len() - 4..]);
            assert_eq!(read(libsf.user_data, buf.as_mut_ptr(), data.len() as i64, 16), 0);
            assert_eq!(read(libsf.user_data, buf.as_mut_ptr(), -1, 16), 0);

            assert!(open(libsf.user_data, c"other.awb".as_ptr()).is_null());
            let reopened = open(libsf.user_data, c"test.acb".as_ptr());
            assert!(!reopened.is_null());
            (*reopened).close.unwrap()(reopened);
        }

        sf.buffered().unwrap();
    }

    #[test]
    fn test_streamfile_companions() {
        fn size(sf: &StreamFile) -> i64 {
            let libsf = unsafe { sf.inner.as_ref() };
            unsafe { libsf.get_size.unwrap()(libsf.user_data) }
        }
        fn open(sf: &StreamFile, name: &CStr) -> Option<StreamFile> {
            let libsf = unsafe { sf.inner.as_ref() };
            let inner = unsafe { libsf.open.unwrap()(libsf.user_data, name.as_ptr()) };
            NonNull::new(inner).map(|inner| StreamFile { inner })
        }

        let acb: Arc<[u8]> = vec![1; 3].into();
        let awb: Arc<[u8]> = vec![2; 5].into();
        for buffered in [false, true] {
            let companions = [("dir/a.acb", Arc::clone(&acb)), ("dir/Key.bin", vec![3; 7].into())];
            let mut sf =
                StreamFile::from_bytes_with_companions("dir/a.awb", Arc::clone(&awb), companions)
                    .unwrap();
            if buffered {
                sf = sf.buffered().unwrap();
            }

            assert_eq!(size(&sf), 5);
            assert_eq!(open(&sf, c"dir/key.bin").as_ref().map(size), Some(7));
            assert!(open(&sf, c"a.acb").is_none());
            assert!(open(&sf, c"dir/b.acb").is_none());

            // a companion can open all the files, also after the first stream is closed
            let companion = open(&sf, c"dir/a.acb").unwrap();
            drop(sf);
            assert_eq!(size(&companion), 3);
            assert_eq!(open(&companion, c"dir/a.acb").as_ref().map(size), Some(3));
            assert_eq!(open(&companion, c"dir/a.awb").as_ref().map(size), Some(5));
        }

        // all the streams are closed
        assert_eq!((Arc::strong_count(&acb), Arc::strong_count(&awb)), (1, 1));
    }

    #[test]
    fn test_streamfile_open_long_path() {
        let dir = tempfile::tempdir().unwrap();
        for name in ["a", "\u{4e0b}\u{8f09}"] {
            let dir = dir.path().join(name).join("b".repeat(200));
            std::fs::create_dir_all(&dir).unwrap();

            let path = dir.join(format!("{}.acb", "c".repeat(100)));
            std::fs::write(&path, [0; 16]).unwrap();
            let sf = StreamFile::open(&path).unwrap();
            let libsf = unsafe { sf.inner.as_ref() };
            assert_eq!(unsafe { libsf.get_size.unwrap()(libsf.user_data) }, 16);
        }
    }

    #[test]
    #[cfg(windows)]
    fn test_with_long_path_prefix() {
        let name = "a".repeat(260);
        for (path, expected) in [
            (r"C:\b\a.acb".to_owned(), r"C:\b\a.acb".to_owned()),
            (format!("C:/b/c/d/{name}"), format!(r"\\?\C:\b\c\d\{name}")),
            (format!(r"\\b\c\d\{name}"), format!(r"\\?\UNC\b\c\d\{name}")),
            (format!(r"\\?\C:\b\{name}"), format!(r"\\?\C:\b\{name}")),
        ] {
            assert_eq!(with_long_path_prefix(path.into()), expected);
        }
    }

    #[test]
    fn test_streamfile_nul_byte() {
        assert!(matches!(StreamFile::open("a\0.acb"), Err(Error::NulByte("path"))));
        assert!(matches!(StreamFile::from_bytes("a\0.acb", []), Err(Error::NulByte("name"))));

        let result = StreamFile::from_bytes_with_companions("a.awb", [], [("a\0.acb", [])]);
        assert!(matches!(result, Err(Error::NulByte("name"))));
    }
}
