use std::sync::{Arc, OnceLock};

/// Maximum raw `.svg` byte size eligible for inline `resvg` rasterization (2 MiB).
/// Larger attachments skip inline rasterization and fall back to the artifact card.
pub const SVG_PREVIEW_MAX_INPUT_BYTES: usize = 2 * 1024 * 1024;

/// Maximum rendered width or height (in pixels) for inline SVG previews.
pub const SVG_PREVIEW_MAX_DIMENSION_PX: u32 = 1200;

/// Maximum decoded byte size for an inline raster `data:` URI inside an SVG.
const SVG_INLINE_DATA_URI_MAX_BYTES: usize = 512 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RasterizedSvg {
    pub png_bytes: Vec<u8>,
    pub width: u32,
    pub height: u32,
}

pub(crate) fn system_font_db() -> Arc<resvg::usvg::fontdb::Database> {
    static FONT_DB: OnceLock<Arc<resvg::usvg::fontdb::Database>> = OnceLock::new();
    FONT_DB
        .get_or_init(|| {
            let mut db = resvg::usvg::fontdb::Database::new();
            db.load_system_fonts();
            Arc::new(db)
        })
        .clone()
}

fn safe_usvg_options() -> resvg::usvg::Options<'static> {
    // Disable all external/filesystem resource loads (`resolve_string` always returns `None`,
    // `resources_dir` is `None`). Inline raster `data:` URIs are bounded and nested SVG
    // `data:image/svg+xml` payloads are blocked to prevent recursive expansion.
    let image_href_resolver = resvg::usvg::ImageHrefResolver {
        resolve_data: Box::new(|mime: &str, data: Arc<Vec<u8>>, _opts| {
            if data.len() > SVG_INLINE_DATA_URI_MAX_BYTES {
                return None;
            }
            match mime.to_ascii_lowercase().as_str() {
                "image/png" => Some(resvg::usvg::ImageKind::PNG(data)),
                "image/jpeg" | "image/jpg" => Some(resvg::usvg::ImageKind::JPEG(data)),
                "image/gif" => Some(resvg::usvg::ImageKind::GIF(data)),
                "image/webp" => Some(resvg::usvg::ImageKind::WEBP(data)),
                _ => None,
            }
        }),
        resolve_string: Box::new(|_href: &str, _opts| None),
    };

    resvg::usvg::Options {
        resources_dir: None,
        image_href_resolver,
        fontdb: system_font_db(),
        ..resvg::usvg::Options::default()
    }
}

/// Compute target raster dimensions `(width, height)` for an SVG of natural size `(w, h)`,
/// capping the longest edge at `max_dim`.
pub fn compute_svg_raster_dimensions(w: f32, h: f32, max_dim: u32) -> Option<(u32, u32)> {
    if max_dim == 0 || !w.is_finite() || !h.is_finite() || w <= 0.0 || h <= 0.0 {
        return None;
    }
    let max_f = max_dim as f32;
    let longest = w.max(h);
    let scale = if longest > max_f {
        max_f / longest
    } else if longest * 2.0 <= max_f {
        2.0
    } else {
        1.0
    };
    let out_w = (w * scale).round().clamp(1.0, max_f) as u32;
    let out_h = (h * scale).round().clamp(1.0, max_f) as u32;
    if out_w == 0 || out_h == 0 {
        return None;
    }
    Some((out_w, out_h))
}

/// Safely parse `.svg` natural dimensions `(width, height)` under the same size,
/// SVGZ, and external-resource restrictions as inline rasterization.
pub fn safe_svg_dimensions(svg_bytes: &[u8]) -> Option<(f32, f32)> {
    if svg_bytes.is_empty()
        || svg_bytes.len() > SVG_PREVIEW_MAX_INPUT_BYTES
        || svg_bytes.starts_with(&[0x1f, 0x8b])
    {
        return None;
    }
    let options = safe_usvg_options();
    let tree = resvg::usvg::Tree::from_data(svg_bytes, &options).ok()?;
    let size = tree.size();
    let (w, h) = (size.width(), size.height());
    (w.is_finite() && h.is_finite() && w > 0.0 && h > 0.0).then_some((w, h))
}

/// Safely parse and rasterize `.svg` bytes into a PNG preview bounded by
/// `SVG_PREVIEW_MAX_INPUT_BYTES` and `SVG_PREVIEW_MAX_DIMENSION_PX`.
pub fn rasterize_svg_preview(svg_bytes: &[u8]) -> Result<RasterizedSvg, String> {
    rasterize_svg_preview_with_limits(
        svg_bytes,
        SVG_PREVIEW_MAX_INPUT_BYTES,
        SVG_PREVIEW_MAX_DIMENSION_PX,
    )
}

pub fn rasterize_svg_preview_with_limits(
    svg_bytes: &[u8],
    max_input_bytes: usize,
    max_dim: u32,
) -> Result<RasterizedSvg, String> {
    if svg_bytes.is_empty() {
        return Err("SVG 데이터가 비어 있어요".to_string());
    }
    if svg_bytes.len() > max_input_bytes {
        return Err(format!(
            "SVG 파일이 인라인 미리보기 크기 제한({max_input_bytes}B)을 초과했어요"
        ));
    }
    // Reject gzipped SVGZ payloads to avoid unbounded decompression bombs.
    if svg_bytes.starts_with(&[0x1f, 0x8b]) {
        return Err("압축된 SVGZ 형식은 인라인 미리보기를 지원하지 않아요".to_string());
    }

    let options = safe_usvg_options();
    let tree = resvg::usvg::Tree::from_data(svg_bytes, &options)
        .map_err(|err| format!("SVG 파싱 실패: {err}"))?;

    let svg_size = tree.size();
    let (out_w, out_h) = compute_svg_raster_dimensions(svg_size.width(), svg_size.height(), max_dim)
        .ok_or_else(|| "SVG 크기가 유효하지 않아요".to_string())?;

    let mut pixmap = resvg::tiny_skia::Pixmap::new(out_w, out_h)
        .ok_or_else(|| "SVG 렌더 버퍼를 할당하지 못했어요".to_string())?;

    let sx = out_w as f32 / svg_size.width();
    let sy = out_h as f32 / svg_size.height();
    resvg::render(
        &tree,
        resvg::tiny_skia::Transform::from_scale(sx, sy),
        &mut pixmap.as_mut(),
    );

    let png_bytes = pixmap
        .encode_png()
        .map_err(|err| format!("SVG PNG 인코딩 실패: {err}"))?;

    Ok(RasterizedSvg {
        png_bytes,
        width: out_w,
        height: out_h,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const PNG_SIGNATURE: &[u8; 8] = b"\x89PNG\r\n\x1a\n";

    #[test]
    fn rasterizes_valid_svg_to_png() {
        let svg = br##"<svg xmlns="http://www.w3.org/2000/svg" width="120" height="80" viewBox="0 0 120 80">
            <rect width="120" height="80" fill="#2563eb"/>
            <circle cx="60" cy="40" r="24" fill="#ffffff"/>
        </svg>"##;

        let out = rasterize_svg_preview(svg).expect("valid SVG should rasterize");
        assert!(out.png_bytes.starts_with(PNG_SIGNATURE));
        // 120x80 is <= 600 so 2x HiDPI scaling applies -> 240x160
        assert_eq!(out.width, 240);
        assert_eq!(out.height, 160);
    }

    #[test]
    fn clamps_oversized_dimensions_to_max_edge() {
        let svg = br##"<svg xmlns="http://www.w3.org/2000/svg" width="4800" height="2400" viewBox="0 0 4800 2400">
            <rect width="4800" height="2400" fill="#10b981"/>
        </svg>"##;

        let out = rasterize_svg_preview(svg).expect("large-dimension SVG should clamp safely");
        assert!(out.png_bytes.starts_with(PNG_SIGNATURE));
        assert_eq!(out.width, SVG_PREVIEW_MAX_DIMENSION_PX);
        assert_eq!(out.height, SVG_PREVIEW_MAX_DIMENSION_PX / 2);
    }

    #[test]
    fn rejects_broken_empty_oversized_and_gzipped_svgs() {
        assert!(rasterize_svg_preview(b"").is_err());
        assert!(rasterize_svg_preview(b"not valid xml at all <svg").is_err());
        assert!(rasterize_svg_preview(b"<html><body>hello</body></html>").is_err());

        // Exceeds input byte cap
        let oversized = vec![b' '; 256];
        let err = rasterize_svg_preview_with_limits(&oversized, 128, SVG_PREVIEW_MAX_DIMENSION_PX)
            .expect_err("oversized payload must fail safely");
        assert!(err.contains("크기 제한"));

        // Rejects gzipped SVGZ header
        let svgz_like = [0x1f, 0x8b, 0x08, 0x00, 0x00, 0x00];
        let err = rasterize_svg_preview(&svgz_like).expect_err("gzipped SVGZ must be rejected");
        assert!(err.contains("SVGZ"));
    }

    #[test]
    fn ignores_external_image_href_without_failing_or_reading_disk() {
        let svg = br##"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" width="100" height="100">
            <rect width="100" height="100" fill="#f8fafc"/>
            <image xlink:href="/etc/passwd" width="50" height="50"/>
            <image href="https://example.invalid/tracker.png" width="50" height="50"/>
        </svg>"##;

        let out = rasterize_svg_preview(svg)
            .expect("SVG with blocked external href should still render safely");
        assert!(out.png_bytes.starts_with(PNG_SIGNATURE));
        assert_eq!(out.width, 200);
        assert_eq!(out.height, 200);
    }

    #[test]
    fn compute_dimensions_handles_extreme_and_invalid_inputs() {
        assert_eq!(compute_svg_raster_dimensions(0.0, 100.0, 1200), None);
        assert_eq!(compute_svg_raster_dimensions(-10.0, 100.0, 1200), None);
        assert_eq!(compute_svg_raster_dimensions(f32::NAN, 100.0, 1200), None);
        assert_eq!(
            compute_svg_raster_dimensions(f32::INFINITY, 100.0, 1200),
            None
        );
        assert_eq!(compute_svg_raster_dimensions(100.0, 100.0, 0), None);

        // Extreme aspect ratio still produces valid >=1px dimensions within 1200px
        let (w, h) = compute_svg_raster_dimensions(100_000.0, 1.0, 1200).unwrap();
        assert_eq!(w, 1200);
        assert_eq!(h, 1);

        // Medium SVG between 601..=1200 renders at 1x
        assert_eq!(
            compute_svg_raster_dimensions(900.0, 600.0, 1200),
            Some((900, 600))
        );
    }
}
