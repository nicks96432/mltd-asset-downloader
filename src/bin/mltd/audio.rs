use anyhow::{Result, anyhow};
use clap::Args;
use mltd::decode::audio::AudioOptions;

#[derive(Debug, Args)]
pub struct AudioArgs {
    /// Audio output format extension
    #[arg(long = "audio-format", value_name = "FORMAT", display_order = 2)]
    #[arg(default_value_t = String::from("wav"))]
    pub format: String,

    /// Audio output codec
    #[arg(long = "audio-codec", value_name = "CODEC", display_order = 2)]
    #[arg(default_value_t = String::from("pcm_s16le"))]
    pub codec: String,

    /// Encoder bit rate in bits per second, defaults to the bit rate of the codec
    ///
    /// This option is unused in lossless codecs, such as `pcm_s16le` and `flac`
    #[arg(long = "audio-bitrate", value_name = "BITRATE", display_order = 2)]
    #[arg(value_parser = parse_bit_rate)]
    pub bit_rate: Option<usize>,

    /// Arguments to pass to ffmpeg encoder for audio output
    ///
    /// Value should be a list of -arg=value pairs separated by commas, for example
    /// `-compression_level=12,-ar=48000`
    #[arg(long = "audio-args", value_name = "ARGS", display_order = 2)]
    #[arg(value_parser = parse_key_val, value_delimiter = ',', allow_hyphen_values = true)]
    pub args: Vec<(String, String)>,
}

impl From<&AudioArgs> for AudioOptions {
    fn from(args: &AudioArgs) -> Self {
        Self {
            format: args.format.clone(),
            codec: args.codec.clone(),
            bit_rate: args.bit_rate,
            ffmpeg_args: args.args.clone(),
        }
    }
}

/// Parses a bit rate such as `320000`, `320k` or `1M`
fn parse_bit_rate(s: &str) -> Result<usize> {
    let (number, multiplier) = match s.strip_suffix(['k', 'K']) {
        Some(number) => (number, 1_000),
        None => s.strip_suffix(['m', 'M']).map_or((s, 1), |number| (number, 1_000_000)),
    };

    number
        .parse::<usize>()
        .ok()
        .and_then(|n| n.checked_mul(multiplier))
        .filter(|&n| n > 0)
        .ok_or_else(|| anyhow!("invalid bit rate: `{s}`"))
}

/// Parses a single key-value pair
fn parse_key_val(s: &str) -> Result<(String, String)> {
    if !s.starts_with('-') {
        return Err(anyhow!("invalid -KEY=value: no `-` found in `{}`", s));
    }
    let Some(pos) = s.find('=') else {
        return Err(anyhow!("invalid -KEY=value: no `=` found in `{}`", s))?;
    };

    Ok((s[1..pos].to_owned(), s[pos + 1..].to_owned()))
}
