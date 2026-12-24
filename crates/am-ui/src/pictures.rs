//! Covers chosen by the user, made ready to be shown and sent to Apple.

use crate::lang::{fill, tr};
use std::io::Cursor;
use std::path::{Path, PathBuf};

use image::metadata::Orientation;
use image::{DynamicImage, GenericImageView, ImageDecoder, ImageReader};

/// The images that can be opened.
pub(crate) const IMAGES: [&str; 4] = ["png", "jpg", "jpeg", "webp"];
/// Longest side of a cover that had to be converted.
const SIDE: u32 = 2000;
/// Apple refuses larger files.
const MAX_BYTES: usize = 10 * 1024 * 1024;

/// The image at `path` as a square JPEG or PNG that Apple takes. One that
/// already is stays where it is; otherwise its middle is written in `dir`.
pub(crate) async fn prepare(dir: PathBuf, path: PathBuf) -> Result<String, String> {
    tokio::task::spawn_blocking(move || {
        let bytes = std::fs::read(&path)
            .map_err(|e| fill("Non riesco a leggere l'immagine: {0}", &[&e]))?;
        Ok(match squared(&bytes)? {
            Some(square) => keep(&dir, &square)?,
            None => path.display().to_string(),
        })
    })
    .await
    .map_err(|e| e.to_string())?
}

/// The picture inside an audio file, written in `dir` to be shown.
pub(crate) async fn embedded(dir: PathBuf, audio: PathBuf) -> Option<String> {
    tokio::task::spawn_blocking(move || {
        let bytes = am_local::embedded_cover(&audio)?;
        let square = squared(&bytes).ok()?;
        keep(&dir, square.as_deref().unwrap_or(&bytes)).ok()
    })
    .await
    .ok()?
}

/// `None` when `bytes` are fine as they are.
fn squared(bytes: &[u8]) -> Result<Option<Vec<u8>>, String> {
    let bad =
        |_| tr("Questa immagine non si può aprire: scegline una JPEG, PNG o WebP").to_string();
    let reader = ImageReader::new(Cursor::new(bytes)).with_guessed_format();
    let reader = reader.map_err(|e| e.to_string())?;
    let taken = matches!(
        reader.format(),
        Some(image::ImageFormat::Jpeg | image::ImageFormat::Png)
    );
    let mut decoder = reader.into_decoder().map_err(bad)?;
    // Photos of a phone are often stored lying down.
    let turned = decoder.orientation().unwrap_or(Orientation::NoTransforms);
    let mut picture = DynamicImage::from_decoder(decoder).map_err(bad)?;
    picture.apply_orientation(turned);
    let (width, height) = picture.dimensions();
    let side = width.min(height);
    let square = width.abs_diff(height) * 100 <= side;
    if taken && square && turned == Orientation::NoTransforms && bytes.len() <= MAX_BYTES {
        return Ok(None);
    }
    let mut picture = picture.crop_imm((width - side) / 2, (height - side) / 2, side, side);
    if side > SIDE {
        picture = picture.resize_exact(SIDE, SIDE, image::imageops::FilterType::Triangle);
    }
    let mut out = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 92)
        .encode_image(&picture.to_rgb8())
        .map_err(|e| e.to_string())?;
    Ok(Some(out))
}

/// Named after the content: the interface keeps covers by their address.
fn keep(dir: &Path, bytes: &[u8]) -> Result<String, String> {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    bytes.hash(&mut hasher);
    let path = dir.join(format!("chosen-{:016x}.img", hasher.finish()));
    std::fs::create_dir_all(dir)
        .and_then(|()| std::fs::write(&path, bytes))
        .map_err(|e| fill("Non riesco a salvare la copertina: {0}", &[&e]))?;
    Ok(path.display().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn png(width: u32, height: u32) -> Vec<u8> {
        // Red on the left, green in the middle, blue on the right.
        let picture = image::RgbImage::from_fn(width, height, |x, _| match x * 3 / width {
            0 => image::Rgb([255, 0, 0]),
            1 => image::Rgb([0, 255, 0]),
            _ => image::Rgb([0, 0, 255]),
        });
        let mut bytes = Cursor::new(Vec::new());
        picture
            .write_to(&mut bytes, image::ImageFormat::Png)
            .expect("png");
        bytes.into_inner()
    }

    #[test]
    fn a_wide_picture_keeps_its_middle_and_a_square_one_is_untouched() {
        assert_eq!(squared(&png(300, 300)), Ok(None));
        let square = squared(&png(300, 100)).expect("image").expect("changed");
        assert!(square.starts_with(&[0xff, 0xd8, 0xff]), "not a JPEG");
        let square = image::load_from_memory(&square).expect("jpeg").to_rgb8();
        assert_eq!(square.dimensions(), (100, 100));
        let middle = square.get_pixel(50, 50);
        assert!(middle[1] > 200 && middle[0] < 60, "{middle:?}");
        assert!(squared(b"not an image").is_err());
    }
}
