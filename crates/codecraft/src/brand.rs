//! CodeCraft's own mark, the fox head: the pictures from `assets/icon` that the toolbar, the welcome screen and the start screen show.

use egui::{Color32, ColorImage, Context, Id, TextureFilter, TextureHandle, TextureOptions};

/// The two pictures of the mark.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mark {
    /// The fox on its green tile.
    Tile,
    /// The fox in white with its ears, eyes and nose cut out, to be tinted.
    Fox,
}

impl Mark {
    fn name(self) -> &'static str {
        match self {
            Mark::Tile => "mark-tile",
            Mark::Fox => "mark-fox",
        }
    }

    fn png(self) -> &'static [u8] {
        match self {
            Mark::Tile => include_bytes!("../../../assets/icon/icon-mark.png"),
            Mark::Fox => include_bytes!("../../../assets/icon/icon-silhouette.png"),
        }
    }
}

/// The picture of `mark`, made on first use and kept.
pub fn texture(ctx: &Context, mark: Mark) -> TextureHandle {
    let id = Id::unique(mark.name());
    if let Some(texture) = ctx.data(|d| d.get_temp::<TextureHandle>(id)) {
        return texture;
    }
    // Mipmaps keep the small tile smooth where it is drawn far below its size.
    let options = TextureOptions::LINEAR.with_mipmap_mode(Some(TextureFilter::Linear));
    let texture = ctx.load_texture(mark.name(), decode(mark.png()), options);
    ctx.data_mut(|d| d.insert_temp(id, texture.clone()));
    texture
}

/// The pixels of a PNG; an empty picture when it can't be read.
fn decode(png: &[u8]) -> ColorImage {
    match eframe::icon_data::from_png_bytes(png) {
        Ok(icon) => ColorImage::from_rgba_unmultiplied([icon.width as usize, icon.height as usize], &icon.rgba),
        Err(_) => ColorImage::filled([1, 1], Color32::TRANSPARENT),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_pictures_of_the_mark_can_be_read() {
        for mark in [Mark::Tile, Mark::Fox] {
            let image = decode(mark.png());
            assert!(
                image.width() > 1 && image.width() == image.height(),
                "{mark:?} is {}x{}",
                image.width(),
                image.height()
            );
        }
    }

    #[test]
    fn the_fox_is_white_with_holes() {
        let image = decode(Mark::Fox.png());
        let middle = image.pixels[image.width() * image.height() / 2 + image.width() / 2];
        let corner = image.pixels[0];
        assert_eq!((middle.r(), middle.a()), (255, 255));
        assert_eq!(corner.a(), 0);
    }

    #[test]
    fn something_that_is_not_a_picture_gives_an_empty_one() {
        let image = decode(b"not a png");
        assert_eq!(image.size, [1, 1]);
        assert_eq!(image.pixels[0].a(), 0);
    }
}
