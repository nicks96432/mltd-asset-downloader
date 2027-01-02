//! Audio files made for the tests.

#[cfg(feature = "ffmpeg")]
use std::path::PathBuf;

#[cfg(feature = "ffmpeg")]
use assert_fs::TempDir;

/// Alignment of the subsongs in an `.awb` file.
const ALIGN: usize = 0x20;

/// An empty output directory, and the path of an input file which is not made yet.
#[cfg(feature = "ffmpeg")]
pub struct TestDir {
    pub input: PathBuf,
    pub output: PathBuf,
    _dir: TempDir,
}

#[cfg(feature = "ffmpeg")]
impl TestDir {
    pub fn new(input_name: &str) -> Self {
        let dir = TempDir::new().unwrap();
        let output = dir.path().join("output");
        std::fs::create_dir(&output).unwrap();

        Self { input: dir.path().join(input_name), output, _dir: dir }
    }

    /// Sorted names of the files in the output directory.
    pub fn output_names(&self) -> Vec<String> {
        let mut names: Vec<_> = std::fs::read_dir(&self.output)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        names
    }
}

/// Makes a PCM WAV file.
pub fn wav(channels: u16, sample_rate: u32, bits: u16, data: &[u8]) -> Vec<u8> {
    let block = channels * bits / 8;
    let data_len = u32::try_from(data.len()).unwrap();

    let mut wav = b"RIFF".to_vec();
    wav.extend((36 + data_len).to_le_bytes());
    wav.extend(b"WAVEfmt ");
    wav.extend(16_u32.to_le_bytes());
    wav.extend([1, channels].map(u16::to_le_bytes).as_flattened());
    wav.extend([sample_rate, sample_rate * u32::from(block)].map(u32::to_le_bytes).as_flattened());
    wav.extend([block, bits].map(u16::to_le_bytes).as_flattened());
    wav.extend(b"data");
    wav.extend(data_len.to_le_bytes());
    wav.extend(data);
    wav
}

/// Makes a WAV file with one second of a square wave, in 16-bit stereo at 44.1 kHz.
pub fn tone(frequency: u32) -> Vec<u8> {
    const SAMPLE_RATE: u32 = 44100;

    let data: Vec<_> = (0..SAMPLE_RATE)
        .flat_map(|i| {
            let is_high = (i * frequency * 2 / SAMPLE_RATE).is_multiple_of(2);
            let sample: i16 = if is_high { 8000 } else { -8000 };
            [sample, sample].map(i16::to_le_bytes)
        })
        .collect();

    wav(2, SAMPLE_RATE, 16, data.as_flattened())
}

/// Makes an `.awb` file with the given subsongs, which have no names.
pub fn awb(subsongs: &[Vec<u8>]) -> Vec<u8> {
    let count = u16::try_from(subsongs.len()).unwrap();

    let mut awb = b"AFS2\x01\x04\x02\x00".to_vec();
    awb.extend(u32::from(count).to_le_bytes());
    awb.extend(u32::try_from(ALIGN).unwrap().to_le_bytes());
    awb.extend((0..count).flat_map(u16::to_le_bytes));

    let mut offset = (awb.len() + (subsongs.len() + 1) * 4).next_multiple_of(ALIGN);
    awb.extend(u32::try_from(offset).unwrap().to_le_bytes());
    for subsong in subsongs {
        offset += subsong.len().next_multiple_of(ALIGN);
        awb.extend(u32::try_from(offset).unwrap().to_le_bytes());
    }

    for subsong in subsongs {
        awb.resize(awb.len().next_multiple_of(ALIGN), 0);
        awb.extend(subsong);
    }
    awb.resize(offset, 0);
    awb
}

/// Makes an `.acb` file with the given embedded audio.
pub fn acb(audio: &[u8]) -> Vec<u8> {
    const STRINGS: &[u8] = b"Header\0Version\0Name\0AwbFile\0";

    // a constant integer, a string in the row, and the audio
    let mut schema = b"\x34\0\0\0\x07\x01\x23\x45\x67".to_vec();
    schema.extend(b"\x5a\0\0\0\x0f");
    schema.extend(b"\x5b\0\0\0\x14");

    // the audio is at the start of the data section
    let mut row = vec![0; 8];
    row.extend(u32::try_from(audio.len()).unwrap().to_be_bytes());

    let rows_offset = 0x18 + schema.len();
    let strings_offset = rows_offset + row.len();
    let data_offset = strings_offset + STRINGS.len();

    let to_u16 = |value: usize| u16::try_from(value).unwrap().to_be_bytes();
    let to_u32 = |value: usize| u32::try_from(value).unwrap().to_be_bytes();
    let mut acb = b"@UTF".to_vec();
    acb.extend(to_u32(data_offset + audio.len()));
    acb.extend(to_u16(1));
    acb.extend(to_u16(rows_offset));
    acb.extend(to_u32(strings_offset));
    acb.extend(to_u32(data_offset));
    acb.extend(to_u32(0));
    acb.extend(to_u16(3));
    acb.extend(to_u16(row.len()));
    acb.extend(to_u32(1));
    acb.extend(schema);
    acb.extend(row);
    acb.extend(STRINGS);
    acb.extend(audio);
    acb
}
