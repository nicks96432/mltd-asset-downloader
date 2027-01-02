//! Unpacks `Texture2D` and `Sprite`.

use std::io::Cursor;
use std::path::Path;

use image::{DynamicImage, ImageFormat};
use mltd_unity::compose::{StripGroups, solve_texture, stack_textures};
use mltd_unity::puzzle::ex4c_name;
use mltd_unity::{Bundle, Object, Sprite};
use mltd_util::sanitize_file_name;
use rayon::iter::{ParallelBridge, ParallelIterator};

use super::output::BundleOutputs;
use crate::error::{Repr, Result};

/// Writes the images of a [`Class::Texture2D`](mltd_unity::Class::Texture2D) to `output_dir` in
/// `outputs`, which are named after the texture and numbered.
///
/// `sprites` are the sprites of the bundle, which can belong to other textures.
///
/// If the texture is a strip of an four-panel comic in `strips`, the whole image is written
/// named after the image.
pub(super) fn extract(
    bundle: &impl Bundle,
    texture: &Object,
    output_dir: &Path,
    format: ImageFormat,
    strips: &StripGroups<'_>,
    sprites: &[(&Object, Sprite)],
    outputs: BundleOutputs<'_>,
) -> Result<()> {
    let strip_group = ex4c_name(&texture.name).and_then(|(name, _)| strips.get_key_value(name));
    match strip_group {
        // writes the whole image once for the first texture only
        Some((name, group)) if group[0] == texture => {
            return extract_strips(bundle, name, group, output_dir, format, outputs);
        }
        Some((name, group)) if group.contains(&texture) => {
            tracing::trace!(
                texture = texture.name,
                image = name,
                "strip is written with the first one"
            );
            return Ok(());
        }
        _ => (),
    }

    let images = solve_texture(bundle, texture, sprites)?;

    // rayon workers do not inherit the span of the caller
    let span = tracing::Span::current();

    let name = sanitize_file_name(&texture.name);
    images.into_iter().enumerate().par_bridge().try_for_each(|(i, image)| -> Result<()> {
        let _entered = span.enter();
        // for example, the texture of a dynamic font is empty until the game uses the font
        if image.width() == 0 || image.height() == 0 {
            tracing::info!(name = texture.name, "texture is empty, skipping");
            return Ok(());
        }
        let path = output_dir.join(format!("{}_{}.{}", name, i, format.extensions_str()[0]));

        write_image(&image, &path, format, outputs)
    })
}

fn write_image(
    image: &DynamicImage,
    path: &Path,
    format: ImageFormat,
    outputs: BundleOutputs<'_>,
) -> Result<()> {
    tracing::info!(output = %path.display(), "writing image");

    let mut data = Cursor::new(Vec::new());
    image.write_to(&mut data, format).map_err(Repr::Image)?;
    outputs.write(path, data.get_ref()).map_err(|e| Repr::io("write image", Some(path), e))?;

    Ok(())
}

/// Writes the image that `strips` are cut from to `output_dir`, named after `name`.
fn extract_strips(
    bundle: &impl Bundle,
    name: &str,
    strips: &[&Object],
    output_dir: &Path,
    format: ImageFormat,
    outputs: BundleOutputs<'_>,
) -> Result<()> {
    tracing::debug!(image = name, strips = strips.len(), "stacking strips of a four-panel comic");
    let image = stack_textures(bundle, strips)?;
    let name = sanitize_file_name(name);
    let path = output_dir.join(format!("{name}.{}", format.extensions_str()[0]));

    write_image(&image, &path, format, outputs)
}
