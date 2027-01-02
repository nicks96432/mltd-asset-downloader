//! Unity `Texture2D` pixel data decoding.

use std::fmt::Formatter;
use std::panic::{AssertUnwindSafe, catch_unwind};

use image::RgbaImage;
use serde::de::{Deserialize, Deserializer, SeqAccess, Visitor};
use texture2ddecoder as t2d;

/// Integer that accepts any integer type of the type tree (rabex is strict about signedness/width).
#[derive(Debug, Default, Clone, Copy)]
pub(super) struct Int(pub i64);

impl<'de> Deserialize<'de> for Int {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        struct IntVisitor;

        impl Visitor<'_> for IntVisitor {
            type Value = Int;

            fn expecting(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
                f.write_str("an integer")
            }

            fn visit_i64<E>(self, v: i64) -> Result<Self::Value, E> {
                Ok(Int(v))
            }

            fn visit_u64<E: serde::de::Error>(self, v: u64) -> Result<Self::Value, E> {
                i64::try_from(v).map(Int).map_err(E::custom)
            }
        }

        deserializer.deserialize_any(IntVisitor)
    }
}

/// Byte array that can be deserialized from either a byte sequence or a (non UTF-8) string.
#[derive(Debug, Default)]
pub(super) struct Bytes(pub Vec<u8>);

impl<'de> Deserialize<'de> for Bytes {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        struct BytesVisitor;

        impl<'de> Visitor<'de> for BytesVisitor {
            type Value = Bytes;

            fn expecting(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
                f.write_str("bytes")
            }

            fn visit_bytes<E>(self, v: &[u8]) -> Result<Self::Value, E> {
                Ok(Bytes(v.to_vec()))
            }

            fn visit_byte_buf<E>(self, v: Vec<u8>) -> Result<Self::Value, E> {
                Ok(Bytes(v))
            }

            fn visit_str<E>(self, v: &str) -> Result<Self::Value, E> {
                Ok(Bytes(v.as_bytes().to_vec()))
            }

            fn visit_seq<A>(self, mut seq: A) -> Result<Self::Value, A::Error>
            where
                A: SeqAccess<'de>,
            {
                let mut bytes = Vec::with_capacity(seq.size_hint().unwrap_or(0).min(1 << 26));
                while let Some(b) = seq.next_element::<u8>()? {
                    bytes.push(b);
                }

                Ok(Bytes(bytes))
            }
        }

        deserializer.deserialize_any(BytesVisitor)
    }
}

/// The pixel data of a texture cannot be decoded.
#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub(super) enum TextureError {
    /// This crate cannot decode the format.
    #[error("unsupported texture format {0}")]
    UnsupportedFormat(i32),

    /// The size or the data of the texture is invalid.
    #[error("{0}")]
    Invalid(String),
}

impl From<String> for TextureError {
    fn from(message: String) -> Self {
        Self::Invalid(message)
    }
}

/// Converts an RGB565 pixel to RGBA8.
fn rgb565(pixel: u16) -> [u8; 4] {
    let [low, high] = pixel.to_le_bytes();
    let (r, g, b) = (high >> 3, (high & 0b111) << 3 | low >> 5, low & 0b1_1111);

    [r << 3 | r >> 2, g << 2 | g >> 4, b << 3 | b >> 2, 255]
}

/// Converts a half-precision float to an 8-bit color value. Values out of `0.0..=1.0` are clamped.
fn half_to_u8(bits: u16) -> u8 {
    let exponent = i32::from(bits >> 10 & 0x1f);
    let mantissa = f32::from(bits & 0x3ff);

    let value = match exponent {
        // negative numbers
        _ if bits >> 15 != 0 => 0.0,
        0 => mantissa * 2_f32.powi(-24),
        // NaN
        31 if mantissa != 0.0 => 0.0,
        _ => (1024.0 + mantissa) * 2_f32.powi(exponent - 25),
    };

    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let color = (value.min(1.0) * 255.0).round() as u8;
    color
}

struct BlockLayout {
    width: u32,
    height: u32,
    bytes: u64,
}

fn block_layout(format: i32) -> Option<BlockLayout> {
    const ASTC_BLOCKS: [u32; 6] = [4, 5, 6, 8, 10, 12];

    let (width, height, bytes) = match format {
        10 | 34 | 41 | 42 | 45 | 46 => (4, 4, 8),
        12 | 25 | 43 | 47 => (4, 4, 16),
        // ASTC_RGB_{4x4..12x12} and ASTC_RGBA_{4x4..12x12}
        48..=59 => {
            let block = ASTC_BLOCKS[usize::try_from(format - 48).ok()? % 6];
            (block, block, 16)
        }
        _ => return None,
    };

    Some(BlockLayout { width, height, bytes })
}

/// Size of the first mip level in bytes.
///
/// # Errors
///
/// Fails when the format is unsupported or the size does not fit in a `u64`.
fn mip0_size(format: i32, width: u32, height: u32) -> Result<u64, TextureError> {
    let (cols, rows, bytes_per_block) = match format {
        1 => (width, height, 1),
        3 => (width, height, 3),
        4 | 5 | 14 => (width, height, 4),
        // RGB565
        7 => (width, height, 2),
        // RGBAHalf
        17 => (width, height, 8),
        // PVRTC_RGB2 / PVRTC_RGBA2, 2 bits per pixel (8x4 blocks, 8 bytes/block)
        30 | 31 => (width.max(16).div_ceil(8), height.max(8).div_ceil(4), 8),
        // PVRTC_RGB4 / PVRTC_RGBA4, 4 bits per pixel (4x4 blocks, 8 bytes/block)
        32 | 33 => (width.max(8).div_ceil(4), height.max(8).div_ceil(4), 8),
        _ => {
            let layout = block_layout(format).ok_or(TextureError::UnsupportedFormat(format))?;
            (width.div_ceil(layout.width), height.div_ceil(layout.height), layout.bytes)
        }
    };

    (u64::from(cols) * u64::from(rows))
        .checked_mul(bytes_per_block)
        .ok_or_else(|| format!("texture size {width}x{height} is too large").into())
}

/// Decodes the first mip level of a texture to RGBA8. Rows are in Unity order (bottom-up).
///
/// # Errors
///
/// Fails when the format is unsupported or the data is malformed.
pub(super) fn decode_texture(
    format: i32,
    width: u32,
    height: u32,
    data: &[u8],
) -> Result<RgbaImage, TextureError> {
    // some formats have a minimum data size, but empty textures have no data
    if width == 0 || height == 0 {
        return Ok(RgbaImage::new(width, height));
    }

    let size = mip0_size(format, width, height)?;
    let data = usize::try_from(size)
        .ok()
        .and_then(|size| data.get(..size))
        .ok_or_else(|| format!("texture data has {} bytes but {size} are required", data.len()))?;

    let raw = match format {
        1 => data.iter().flat_map(|&a| [255, 255, 255, a]).collect(),
        3 => data.as_chunks::<3>().0.iter().flat_map(|[r, g, b]| [*r, *g, *b, 255]).collect(),
        4 => data.to_vec(),
        5 => data.as_chunks::<4>().0.iter().flat_map(|[a, r, g, b]| [*r, *g, *b, *a]).collect(),
        // RGB565
        7 => data.as_chunks().0.iter().flat_map(|b| rgb565(u16::from_le_bytes(*b))).collect(),
        // RGBAHalf
        17 => data.as_chunks().0.iter().map(|b| half_to_u8(u16::from_le_bytes(*b))).collect(),
        14 => data.as_chunks::<4>().0.iter().flat_map(|[b, g, r, a]| [*r, *g, *b, *a]).collect(),
        _ => {
            let (cols, rows) = (width as usize, height as usize);
            let pixel_count = cols
                .checked_mul(rows)
                .filter(|count| {
                    count.checked_mul(4).is_some_and(|len| isize::try_from(len).is_ok())
                })
                .ok_or_else(|| format!("texture size {width}x{height} is too large"))?;
            let mut pixels = vec![0_u32; pixel_count];
            decode_compressed(format, data, cols, rows, &mut pixels)?;

            pixels
                .iter()
                .flat_map(|p| {
                    let [blue, green, red, alpha] = p.to_le_bytes();
                    [red, green, blue, alpha]
                })
                .collect()
        }
    };

    RgbaImage::from_raw(width, height, raw)
        .ok_or_else(|| "invalid image dimensions".to_owned().into())
}

fn decode_compressed(
    format: i32,
    data: &[u8],
    w: usize,
    h: usize,
    out: &mut [u32],
) -> Result<(), TextureError> {
    // the decoders index their lookup tables with values read from the data and panic on
    // malformed blocks, which must not take the whole process down. This has no effect on
    // targets that abort on panic, such as WASI.
    catch_unwind(AssertUnwindSafe(|| {
        let result = match format {
            10 => t2d::decode_bc1(data, w, h, out),
            12 => t2d::decode_bc3(data, w, h, out),
            25 => t2d::decode_bc7(data, w, h, out),
            30 | 31 => t2d::decode_pvrtc_2bpp(data, w, h, out),
            32 | 33 => t2d::decode_pvrtc_4bpp(data, w, h, out),
            34 => t2d::decode_etc1(data, w, h, out),
            41 => t2d::decode_eacr(data, w, h, out),
            42 => t2d::decode_eacr_signed(data, w, h, out),
            43 => t2d::decode_eacrg(data, w, h, out),
            45 => t2d::decode_etc2_rgb(data, w, h, out),
            46 => t2d::decode_etc2_rgba1(data, w, h, out),
            47 => t2d::decode_etc2_rgba8(data, w, h, out),
            48..=59 => {
                let layout = block_layout(format).ok_or(TextureError::UnsupportedFormat(format))?;
                t2d::decode_astc(data, w, h, layout.width as usize, layout.height as usize, out)
            }
            _ => return Err(TextureError::UnsupportedFormat(format)),
        };

        result.map_err(|message| message.to_owned().into())
    }))
    .unwrap_or_else(|_| Err("texture data is malformed".to_owned().into()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_mip0_size() {
        assert_eq!(mip0_size(4, 3, 5), Ok(60));
        assert_eq!(mip0_size(30, 4, 4), Ok(32));
        assert_eq!(mip0_size(33, 16, 16), Ok(128));
        assert_eq!(mip0_size(47, 5, 4), Ok(32));
        assert_eq!(mip0_size(47, 65536, 65536), Ok(1 << 32));
        assert!(mip0_size(4, u32::MAX, u32::MAX).is_err());
        assert_eq!(mip0_size(-1, 4, 4), Err(TextureError::UnsupportedFormat(-1)));
    }

    #[test]
    fn test_decode_rgb565() {
        let data = [0xf800_u16, 0x07e0, 0x001f, 0x8410].map(u16::to_le_bytes);
        let image = decode_texture(7, 2, 2, data.as_flattened()).unwrap();
        assert_eq!(
            image.into_raw().as_chunks().0,
            [[255, 0, 0, 255], [0, 255, 0, 255], [0, 0, 255, 255], [132, 130, 132, 255]]
        );
        assert!(decode_texture(7, 2, 2, &[0; 7]).is_err());
    }

    #[test]
    fn test_decode_rgba_half() {
        let data = [0x3c00_u16, 0x3800, 0, 0x4000, 0xbc00, 0x7e00, 0x7c00, 1].map(u16::to_le_bytes);
        let image = decode_texture(17, 2, 1, data.as_flattened()).unwrap();
        assert_eq!(image.into_raw(), [255, 128, 0, 255, 0, 0, 255, 0]);
    }

    #[test]
    fn test_decode_empty_texture() {
        for format in [1, 4, 7, 17, 30, 31, 32, 33, 34, 47, 48] {
            for (width, height) in [(0, 0), (0, 4), (4, 0)] {
                let image = decode_texture(format, width, height, &[]).unwrap();
                assert_eq!(image.dimensions(), (width, height), "format {format}");
            }
        }
    }

    #[test]
    fn test_decode_pvrtc_non_aligned() {
        for (format, width, height, expected_size) in
            [(30, 25, 8, 64), (31, 16, 13, 64), (32, 13, 13, 128), (33, 13, 13, 128)]
        {
            assert_eq!(mip0_size(format, width, height).unwrap(), expected_size);
            let data = vec![0_u8; usize::try_from(expected_size).unwrap()];
            let image = decode_texture(format, width, height, &data).unwrap();
            assert_eq!(image.dimensions(), (width, height));
        }
    }

    #[test]
    fn test_decode_texture_too_large() {
        assert!(decode_texture(47, 65536, 65536, &[]).is_err());
        assert!(decode_texture(4, u32::MAX, u32::MAX, &[]).is_err());
    }
}
