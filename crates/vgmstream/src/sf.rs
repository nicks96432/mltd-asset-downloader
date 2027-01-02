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
    /// Formats that need a companion file cannot be opened, for example a separate
    /// `.awb` of an `.acb`.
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
        let Ok(name) = CString::new(name) else {
            return Err(Error::NulByte("name"));
        };

        Ok(Self { inner: MemoryFile { name, data: data.into() }.into_libsf() })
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

/// The `user_data` of a `libstreamfile_t` made by [`StreamFile::from_bytes`].
struct MemoryFile {
    name: CString,
    data: Arc<[u8]>,
}

impl MemoryFile {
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
        unsafe { &*user_data.cast::<Self>() }
    }

    unsafe extern "C" fn read(
        user_data: *mut c_void,
        dst: *mut u8,
        offset: i64,
        length: c_int,
    ) -> c_int {
        let this = unsafe { Self::from_user_data(user_data) };
        let (Ok(offset), Ok(length)) = (usize::try_from(offset), usize::try_from(length)) else {
            return 0;
        };
        let Some(src) = this.data.get(offset..) else {
            return 0;
        };

        let count = length.min(src.len());
        if dst.is_null() || count == 0 {
            return 0;
        }
        unsafe { std::ptr::copy_nonoverlapping(src.as_ptr(), dst, count) };

        c_int::try_from(count).unwrap_or(0)
    }

    unsafe extern "C" fn get_size(user_data: *mut c_void) -> i64 {
        let this = unsafe { Self::from_user_data(user_data) };
        i64::try_from(this.data.len()).unwrap_or(i64::MAX)
    }

    unsafe extern "C" fn get_name(user_data: *mut c_void) -> *const c_char {
        unsafe { Self::from_user_data(user_data) }.name.as_ptr()
    }

    unsafe extern "C" fn open(
        user_data: *mut c_void,
        filename: *const c_char,
    ) -> *mut vgmstream_sys::libstreamfile_t {
        let this = unsafe { Self::from_user_data(user_data) };
        if filename.is_null() || unsafe { CStr::from_ptr(filename) } != this.name.as_c_str() {
            return std::ptr::null_mut();
        }

        Self { name: this.name.clone(), data: Arc::clone(&this.data) }.into_libsf().as_ptr()
    }

    unsafe extern "C" fn close(libsf: *mut vgmstream_sys::libstreamfile_t) {
        if libsf.is_null() {
            return;
        }

        let libsf = unsafe { Box::from_raw(libsf) };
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
    }
}
