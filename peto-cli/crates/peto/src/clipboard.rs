//! System clipboard access and image preparation.
use std::{io::Cursor, path::Path};

use anyhow::{Context, Result, bail};
use base64::{Engine, prelude::BASE64_STANDARD};
use image::{DynamicImage, ImageFormat, ImageReader, RgbaImage};

/// Longest side sent to the model; larger pictures only cost tokens.
const MAX_SIDE: u32 = 2000;
/// Peto Web accepts at most 3 MB for one image.
const MAX_BYTES: usize = 3 * 1024 * 1024;
const MAX_FILE: u64 = 30 * 1024 * 1024;

/// An image as the engine's prompt accepts it.
#[derive(Clone, Debug, PartialEq)]
pub struct Picture {
    /// Base64 bytes.
    pub data: String,
    pub media_type: &'static str,
}

pub fn copy(text: &str) -> Result<()> {
    arboard::Clipboard::new()?.set_text(text)?;
    Ok(())
}

pub fn text() -> Option<String> {
    arboard::Clipboard::new().ok()?.get_text().ok().filter(|text| !text.is_empty())
}

/// The picture on the clipboard, if it holds one.
pub fn picture() -> Option<Picture> {
    let image = arboard::Clipboard::new().ok()?.get_image().ok()?;
    let pixels = RgbaImage::from_raw(image.width as u32, image.height as u32, image.bytes.into_owned())?;
    encode(DynamicImage::ImageRgba8(pixels)).ok()
}

/// Reads an image file, such as one dragged into the terminal. `None` when the text is not the path of an image.
pub fn picture_file(text: &str) -> Option<Result<Picture>> {
    let path = text.trim().trim_matches(['"', '\'']);
    if path.contains('\n') || path.len() > 1000 {
        return None;
    }
    let path = Path::new(path);
    let extension = path.extension()?.to_str()?.to_ascii_lowercase();
    let known = matches!(extension.as_str(), "png" | "jpg" | "jpeg" | "gif" | "webp");
    (known && path.is_absolute() && path.is_file()).then(|| read(path))
}

fn read(path: &Path) -> Result<Picture> {
    if path.metadata()?.len() > MAX_FILE {
        bail!("{}", crate::lang::tr("Ảnh lớn hơn 30 MB.", "The image is larger than 30 MB."));
    }
    let image = ImageReader::open(path)?.with_guessed_format()?.decode().context("image")?;
    encode(image)
}

/// Scales and encodes a picture within the limits: PNG when it fits, JPEG otherwise.
fn encode(mut image: DynamicImage) -> Result<Picture> {
    if image.width().max(image.height()) > MAX_SIDE {
        image = image.resize(MAX_SIDE, MAX_SIDE, image::imageops::FilterType::Triangle);
    }
    let write = |image: &DynamicImage, format| -> Result<Vec<u8>> {
        let mut bytes = Cursor::new(vec![]);
        image.write_to(&mut bytes, format)?;
        Ok(bytes.into_inner())
    };
    let png = write(&image, ImageFormat::Png)?;
    if png.len() <= MAX_BYTES {
        return Ok(Picture { data: BASE64_STANDARD.encode(png), media_type: "image/png" });
    }
    let jpeg = write(&DynamicImage::ImageRgb8(image.to_rgb8()), ImageFormat::Jpeg)?;
    if jpeg.len() > MAX_BYTES {
        bail!("{}", crate::lang::tr("Ảnh quá lớn để gửi.", "The image is too large to send."));
    }
    Ok(Picture { data: BASE64_STANDARD.encode(jpeg), media_type: "image/jpeg" })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shrinks_large_pictures() {
        let picture = encode(DynamicImage::new_rgb8(5000, 100)).unwrap();
        let bytes = BASE64_STANDARD.decode(picture.data).unwrap();
        let decoded = image::load_from_memory(&bytes).unwrap();
        assert_eq!((decoded.width(), picture.media_type), (MAX_SIDE, "image/png"));
    }

    #[test]
    fn only_real_image_paths_attach() {
        assert!(picture_file("sửa giúp mình tệp a.png").is_none());
        assert!(picture_file("C:\\khong-co\\a.png").is_none());
        let path = std::env::temp_dir().join(format!("peto-{}.png", std::process::id()));
        DynamicImage::new_rgb8(2, 2).save(&path).unwrap();
        assert!(picture_file(&format!("\"{}\"", path.display())).unwrap().is_ok());
        std::fs::remove_file(path).unwrap();
    }
}
