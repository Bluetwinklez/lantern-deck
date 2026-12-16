//! SVG picture decoding through the shared bounded parser and renderer.

use std::sync::atomic::{AtomicBool, Ordering};

use lantern_svg::tree::{self, Limits, draw, usvg};

pub use lantern_svg::sniff::is_svg;

fn parse(bytes: &[u8]) -> Option<usvg::Tree> {
    let limits = Limits { bytes: 8 << 20, depth: 24, tree_depth: 24, xml_nodes: 100_000, allow_dtd: false, ..Limits::default() };
    let missing_image = AtomicBool::new(false);
    let options = usvg::Options {
        // Documents have no authority to resolve file paths or to decode recursive data URLs.
        image_href_resolver: usvg::ImageHrefResolver {
            resolve_data: Box::new(|_, _, _| {
                missing_image.store(true, Ordering::Relaxed);
                None
            }),
            resolve_string: Box::new(|_, _| {
                missing_image.store(true, Ordering::Relaxed);
                None
            }),
        },
        ..Default::default()
    };
    let text = lantern_svg::svgz::text(bytes, limits.bytes).ok()?;
    let checked = tree::preflight(&text, &limits).ok()?;
    if checked.unsupported_elements().iter().any(|(name, _)| matches!(*name, "text" | "foreignObject")) {
        return None;
    }
    let parsed = checked.parse(&options).ok()?;
    // Let the caller use the PNG fallback instead of a partial SVG.
    (!missing_image.load(Ordering::Relaxed)).then_some(parsed)
}

pub(crate) fn size(bytes: &[u8]) -> Option<(f64, f64)> {
    let size = parse(bytes)?.size();
    Some((f64::from(size.width()), f64::from(size.height())))
}

pub(crate) fn decode(bytes: &[u8], side: u32) -> Option<image::RgbaImage> {
    let tree = parse(bytes)?;
    let size = tree.size();
    let (w, h) = (size.width(), size.height());
    let scale = side.clamp(1, 4096) as f32 / w.max(h);
    if !scale.is_finite() {
        return None;
    }
    let (width, height) = ((w * scale).round().max(1.0) as u32, (h * scale).round().max(1.0) as u32);
    let transform = usvg::Transform::from_scale(scale, scale);
    let pixmap = draw::render(&tree, transform, width, height, 0, 128 << 20).ok()?;
    // The media cache, image adjustments and PNG encoder take straight RGBA.
    let mut rgba = pixmap.take();
    for px in rgba.chunks_exact_mut(4) {
        let alpha = u32::from(px[3]);
        if (1..255).contains(&alpha) {
            for c in &mut px[..3] {
                *c = ((u32::from(*c) * 255 + alpha / 2) / alpha).min(255) as u8;
            }
        }
    }
    image::RgbaImage::from_raw(width, height, rgba)
}

#[cfg(test)]
mod tests {
    use super::{decode, size};

    const ICON: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" width="20" height="10"><rect width="20" height="10" fill="red" fill-opacity=".5"/></svg>"#;

    #[test]
    fn draws_svg_at_the_requested_resolution() {
        assert_eq!(size(ICON), Some((20.0, 10.0)));
        for side in [32, 128] {
            let image = decode(ICON, side);
            assert_eq!(image.as_ref().map(image::RgbaImage::dimensions), Some((side, side / 2)));
            assert_eq!(image.as_ref().map(|image| image.get_pixel(3, 3).0), Some([255, 0, 0, 128]));
        }
    }

    #[test]
    fn rejects_malformed_and_deep_svg() {
        assert!(decode(b"<svg><rect", 16).is_none());
        assert!(
            decode(
                br#"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10"><image href="local.png" width="10" height="10"/></svg>"#,
                16,
            )
            .is_none()
        );
        let deep = format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10">{}<rect width="10" height="10"/>{}</svg>"#,
            "<g>".repeat(32),
            "</g>".repeat(32)
        );
        assert!(decode(deep.as_bytes(), 16).is_none());
    }
}
