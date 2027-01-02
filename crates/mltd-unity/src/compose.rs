//! Puts the images together that are cut into the sprites or the textures of a bundle.

use std::collections::BTreeMap;

use image::{DynamicImage, GenericImageView};

use crate::error::Result;
use crate::puzzle::{ex4c_name, solve_puzzle, stack_strips};
use crate::{Bundle, Class, Object, Rect, Sprite};

/// The textures that are the strips of an image, by the name of the image. The strips of an
/// image are in the order from top to bottom.
pub type StripGroups<'a> = BTreeMap<&'a str, Vec<&'a Object>>;

/// Finds the textures of a bundle that are the strips of an four-panel comics.
///
/// An image is found only if its strips are numbered from 0 without gaps, and it has at least
/// 2 of them.
#[must_use]
pub fn strip_groups(bundle: &impl Bundle) -> StripGroups<'_> {
    let mut positions: BTreeMap<&str, BTreeMap<u32, &Object>> = BTreeMap::new();
    for texture in bundle.objects().iter().filter(|o| o.class == Class::Texture2D) {
        if let Some((name, position)) = ex4c_name(&texture.name) {
            positions.entry(name).or_default().insert(position, texture);
        }
    }

    positions
        .into_iter()
        .filter(|(_, strips)| strips.len() >= 2 && strips.keys().zip(0..).all(|(&p, i)| p == i))
        .map(|(name, strips)| (name, strips.into_values().collect()))
        .collect()
}

/// Stacks the textures `strips` from top to bottom, which are a group of [`strip_groups`].
///
/// # Errors
///
/// This function fails if any of the textures cannot be read.
pub fn stack_textures(bundle: &impl Bundle, strips: &[&Object]) -> Result<DynamicImage> {
    let images = strips.iter().map(|strip| bundle.texture(strip)).collect::<Result<Vec<_>>>()?;

    if images.iter().any(|image| image.width() != images[0].width()) {
        let name = strips[0].name.as_str();
        tracing::warn!(name, "strips are not equally wide, padding the narrower ones");
    }

    Ok(stack_strips(&images))
}

/// Gets the images of a texture, with the puzzle solved if it is one.
///
/// `sprites` are the sprites of the bundle, which can belong to other textures. If they are not
/// the pieces of a known puzzle, the image of the texture is returned as it is.
///
/// # Errors
///
/// This function fails if the texture cannot be read.
pub fn solve_texture(
    bundle: &impl Bundle,
    texture: &Object,
    sprites: &[(&Object, Sprite)],
) -> Result<Vec<DynamicImage>> {
    let image = bundle.texture(texture)?;

    let mut rects = Vec::new();
    for (object, sprite) in sprites {
        if sprite.texture_id != texture.path_id {
            continue;
        }
        tracing::trace!(sprite = object.name, rect = ?sprite.rect, "found sprite of the texture");

        let Rect { x, y, width, height } = sprite.rect;
        let exceeds =
            |start: u32, len: u32, bound: u32| start.checked_add(len).is_none_or(|e| e > bound);
        if exceeds(x, width, image.width()) || exceeds(y, height, image.height()) {
            tracing::warn!(name = object.name, "sprite rect is out of the texture, skipping");
            continue;
        }

        // pieces are in the order of the number at the end of the name, and the ones without
        // a number come last
        let piece_number = object
            .name
            .rsplit_once('_')
            .and_then(|(_, n)| n.parse::<u32>().ok())
            .unwrap_or(u32::MAX);
        // the rectangles of sprites are measured from the bottom left corner
        let top = image.height() - y - height;
        rects.push((piece_number, &object.name, image.view(x, top, width, height)));
    }
    rects.sort_by(|a, b| (a.0, a.1).cmp(&(b.0, b.1)));

    let pieces = rects.into_iter().map(|(_, _, piece)| piece).collect::<Vec<_>>();
    tracing::debug!(
        texture = texture.name,
        width = image.width(),
        height = image.height(),
        pieces = pieces.len(),
        "solving puzzle"
    );
    let images = match solve_puzzle(&texture.name, &pieces) {
        Ok(images) => images,
        Err(e) => {
            tracing::warn!(
                texture = texture.name,
                error = &e as &dyn std::error::Error,
                "using original image"
            );
            vec![image]
        }
    };

    Ok(images)
}
