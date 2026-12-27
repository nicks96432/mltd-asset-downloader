//! Reads the size of the audio embedded in `.acb` files.
//!
//! An `.acb` file is a `@UTF` table. Its `AwbFile` column has the embedded audio, and is empty if
//! all the audio is in the `.awb` file. vgmstream returns the same error for an empty column and
//! for damaged audio, so the column is read here to tell them apart.
//!
//! See `src/util/cri_utf.c` in vgmstream for the full format.

/// Header of a `.acb` file, which is at the start of the file.
#[non_exhaustive]
pub struct Header {
    pub table_size: u32,
    pub rows_offset: u16,
    pub strings_offset: u32,
    pub column_count: u16,
    pub row_count: u32,
}

impl Header {
    pub const MAGIC: &[u8] = b"@UTF";
    /// Size of the header.
    pub const SIZE: usize = 0x20;

    /// Reads the header of the file with the content `acb`.
    ///
    /// Returns [`None`] if the file is too short or does not start with the magic.
    pub fn parse(acb: &[u8]) -> Option<Self> {
        const OFFSET_BASE: u16 = 8;

        if !acb.starts_with(Self::MAGIC) {
            return None;
        }

        Some(Self {
            table_size: read_u32(acb, 0x04)?.checked_add(OFFSET_BASE.into())?,
            rows_offset: read_u16(acb, 0x0a)?.checked_add(OFFSET_BASE)?,
            strings_offset: read_u32(acb, 0x0c)?.checked_add(OFFSET_BASE.into())?,
            column_count: read_u16(acb, 0x18)?,
            row_count: read_u32(acb, 0x1c)?,
        })
    }
}

/// The value of the column is in the schema, and is the same for all rows.
const FLAG_DEFAULT: u8 = 0x20;

/// The value of the column is in the rows.
const FLAG_ROW: u8 = 0x40;

/// Bits of the column information that are the type of the value.
const TYPE_MASK: u8 = 0x0f;

const COLUMN_TYPE_U8: u8 = 0x00;
const COLUMN_TYPE_I8: u8 = 0x01;
const COLUMN_TYPE_U16: u8 = 0x02;
const COLUMN_TYPE_I16: u8 = 0x03;
const COLUMN_TYPE_U32: u8 = 0x04;
const COLUMN_TYPE_I32: u8 = 0x05;
const COLUMN_TYPE_U64: u8 = 0x06;
const COLUMN_TYPE_I64: u8 = 0x07;
const COLUMN_TYPE_F32: u8 = 0x08;
const COLUMN_TYPE_STRING: u8 = 0x0a;
const COLUMN_TYPE_VLDATA: u8 = 0x0b;

fn read_u16(data: &[u8], offset: usize) -> Option<u16> {
    let bytes = data.get(offset..)?.first_chunk()?;
    Some(u16::from_be_bytes(*bytes))
}

fn read_u32(data: &[u8], offset: usize) -> Option<u32> {
    let bytes = data.get(offset..)?.first_chunk()?;
    Some(u32::from_be_bytes(*bytes))
}

/// Size of a value in a table, or [`None`] if the type is unknown.
const fn value_size(value_type: u8) -> Option<usize> {
    match value_type {
        COLUMN_TYPE_U8 | COLUMN_TYPE_I8 => Some(1),
        COLUMN_TYPE_U16 | COLUMN_TYPE_I16 => Some(2),
        COLUMN_TYPE_U32 | COLUMN_TYPE_I32 | COLUMN_TYPE_F32 | COLUMN_TYPE_STRING => Some(4),
        COLUMN_TYPE_U64 | COLUMN_TYPE_I64 | COLUMN_TYPE_VLDATA => Some(8),
        _ => None,
    }
}

/// Gets the size of the audio embedded in the `.acb` file with the content `acb`.
///
/// Returns [`None`] if the file is damaged or is not an `.acb` file.
pub fn audio_size(acb: &[u8]) -> Option<u32> {
    let header = Header::parse(acb)?;
    if header.table_size as usize != acb.len() || header.row_count != 1 {
        return None;
    }

    let mut schema_pos = Header::SIZE;
    let mut row_pos: usize = header.rows_offset.into();
    for _ in 0..header.column_count {
        let info = *acb.get(schema_pos)?;
        let name_offset = header.strings_offset.checked_add(read_u32(acb, schema_pos + 1)?)?;
        let name_offset = usize::try_from(name_offset).ok()?;
        schema_pos += 5;

        let value_type = info & TYPE_MASK;
        let size = value_size(value_type)?;
        let value_position = if info & FLAG_DEFAULT != 0 {
            schema_pos += size;
            schema_pos - size
        } else if info & FLAG_ROW != 0 {
            row_pos += size;
            row_pos - size
        } else {
            return None;
        };

        if acb.get(name_offset..)?.starts_with(b"AwbFile\0") {
            // skips the offset of the data
            return if value_type == COLUMN_TYPE_VLDATA {
                read_u32(acb, value_position + 4)
            } else {
                None
            };
        }
    }

    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::decode::audio::fixtures::acb;

    #[test]
    fn test_embedded_audio_size() {
        assert_eq!(audio_size(&acb(&[])), Some(0));
        assert_eq!(audio_size(&acb(&[0; 1234])), Some(1234));
    }

    #[test]
    fn test_embedded_audio_size_of_damaged_file() {
        let acb = acb(&[]);
        for len in 0..acb.len() {
            assert_eq!(audio_size(&acb[..len]), None);
        }

        // the result does not matter, but it must not panic
        for i in 8..acb.len() {
            let mut damaged = acb.clone();
            damaged[i] = 0xff;
            audio_size(&damaged);
        }
    }
}
