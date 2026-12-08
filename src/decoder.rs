use std::fs::File;
use std::io::{BufReader, Cursor, Read};
use std::path::Path;
use std::time::{Duration, Instant};

use egui::{Color32, ColorImage};
use image::codecs::gif::GifDecoder;
use image::codecs::webp::WebPDecoder;
use image::imageops::FilterType;
use image::{AnimationDecoder, DynamicImage, ImageReader, RgbaImage};

use crate::formats::{ext_lower, format_label, is_heif_ext, is_jxr_ext, is_raw_ext};
use crate::metadata::PhotoMetadata;

const FAST_PREVIEW_THRESHOLD_BYTES: u64 = 450_000;
const FAST_PREVIEW_MAX_SIDE: u32 = 1920;
const MIP_TRIGGER_SIDE: u32 = 2048;
const RADAR_MAX_SIDE: u32 = 160;

#[derive(Clone)]
pub struct DecodedFrame {
    pub width: u32,
    pub height: u32,
    pub pbgra: Vec<u32>,
    pub mip_width: u32,
    pub mip_height: u32,
    pub mip_pbgra: Vec<u32>,
    pub radar_image: Option<ColorImage>,
    pub delay: Duration,
}

impl DecodedFrame {
    pub fn from_pbgra(
        width: u32,
        height: u32,
        pbgra: Vec<u32>,
        delay: Duration,
        build_radar: bool,
    ) -> Self {
        let (mip_width, mip_height, mip_pbgra) =
            if width > MIP_TRIGGER_SIDE || height > MIP_TRIGGER_SIDE {
                resize_pbgra_fit(width, height, &pbgra, FAST_PREVIEW_MAX_SIDE)
            } else {
                (0, 0, Vec::new())
            };

        let radar_image = if build_radar {
            let (rw, rh, r_src) = if mip_width > 0 {
                (mip_width, mip_height, &mip_pbgra)
            } else {
                (width, height, &pbgra)
            };
            let (tw, th, small) = if rw > RADAR_MAX_SIDE || rh > RADAR_MAX_SIDE {
                resize_pbgra_fit(rw, rh, r_src, RADAR_MAX_SIDE)
            } else {
                (rw, rh, r_src.clone())
            };
            Some(pbgra_to_color_image(tw, th, &small))
        } else {
            None
        };

        Self {
            width,
            height,
            pbgra,
            mip_width,
            mip_height,
            mip_pbgra,
            radar_image,
            delay,
        }
    }
}

#[derive(Clone)]
pub struct DecodedImage {
    pub frames: Vec<DecodedFrame>,
    pub original_width: u32,
    pub original_height: u32,
    pub metadata: PhotoMetadata,
    pub format: String,
    pub has_transparency: bool,
    pub decoded_in_ms: u64,
    pub is_preview: bool,
}

impl DecodedImage {
    pub fn byte_size(&self) -> usize {
        self.frames
            .iter()
            .map(|f| (f.pbgra.len() + f.mip_pbgra.len()) * 4)
            .sum()
    }
}

pub struct ThumbnailRgba {
    pub color_image: ColorImage,
}

#[inline]
pub fn pack_pbgra(r: u8, g: u8, b: u8, a: u8) -> u32 {
    if a == 255 {
        0xFF00_0000 | ((r as u32) << 16) | ((g as u32) << 8) | (b as u32)
    } else if a == 0 {
        0
    } else {
        let a32 = a as u32;
        let pr = ((r as u32 * a32 + 127) / 255) & 0xFF;
        let pg = ((g as u32 * a32 + 127) / 255) & 0xFF;
        let pb = ((b as u32 * a32 + 127) / 255) & 0xFF;
        (a32 << 24) | (pr << 16) | (pg << 8) | pb
    }
}

/// Attempts an ultra-fast screen-sized preview for large or heavy formats so the photo
/// appears on screen immediately while full resolution finishes decoding in the background.
pub fn decode_fast_preview(path: &Path) -> Option<DecodedImage> {
    let start = Instant::now();
    let ext = ext_lower(path);
    let file_size = std::fs::metadata(path).map(|m| m.len()).unwrap_or(0);

    let wants_preview = is_raw_ext(&ext)
        || is_heif_ext(&ext)
        || is_jxr_ext(&ext)
        || (file_size >= FAST_PREVIEW_THRESHOLD_BYTES
            && matches!(
                ext.as_str(),
                "jpg" | "jpeg" | "jpe" | "jfif" | "png" | "tif" | "tiff" | "bmp"
            ));

    if !wants_preview {
        return None;
    }

    let meta = PhotoMetadata::from_path(path);
    let format = format_label(path);

    if is_raw_ext(&ext)
        && let Ok(mut img) = decode_raw_preview_with_rawler(path)
    {
        img = apply_exif_orientation(img, meta.orientation);
        let ow = img.width();
        let oh = img.height();
        if ow > FAST_PREVIEW_MAX_SIDE || oh > FAST_PREVIEW_MAX_SIDE {
            img = resize_dynamic_fit(img, FAST_PREVIEW_MAX_SIDE);
        }
        let w = img.width();
        let h = img.height();
        let (pbgra, has_transparency) = dynamic_to_pbgra(img, false);
        return Some(DecodedImage {
            frames: vec![DecodedFrame::from_pbgra(
                w,
                h,
                pbgra,
                Duration::from_millis(100),
                true,
            )],
            original_width: ow,
            original_height: oh,
            metadata: meta,
            format,
            has_transparency,
            decoded_in_ms: start.elapsed().as_millis() as u64,
            is_preview: true,
        });
    }

    #[cfg(windows)]
    {
        if let Ok(wic) = crate::wic::decode_with_wic_pbgra(path, Some(FAST_PREVIEW_MAX_SIDE), true)
        {
            let mut ow = wic.original_width;
            let mut oh = wic.original_height;
            let orient_applied = is_heif_ext(&ext);
            let (w, h, pbgra) = if !orient_applied && meta.orientation > 1 {
                if matches!(meta.orientation, 5..=8) {
                    std::mem::swap(&mut ow, &mut oh);
                }
                apply_exif_orientation_pbgra(wic.width, wic.height, &wic.pixels, meta.orientation)
            } else {
                (wic.width, wic.height, wic.pixels)
            };

            let allow_alpha = ext == "png" || ext == "tiff" || ext == "tif";
            let has_transparency = allow_alpha && sample_pbgra_has_transparency(&pbgra);
            let is_full_already =
                wic.width == wic.original_width && wic.height == wic.original_height;
            return Some(DecodedImage {
                frames: vec![DecodedFrame::from_pbgra(
                    w,
                    h,
                    pbgra,
                    Duration::from_millis(100),
                    true,
                )],
                original_width: ow,
                original_height: oh,
                metadata: meta,
                format,
                has_transparency,
                decoded_in_ms: start.elapsed().as_millis() as u64,
                is_preview: !is_full_already,
            });
        }
    }

    None
}

pub fn decode_full_image(path: &Path, max_texture_side: u32) -> Result<DecodedImage, String> {
    let start = Instant::now();
    let ext = ext_lower(path);
    let format = format_label(path);

    // Animated GIF / WebP check
    if ext == "gif"
        && let Ok(frames) = decode_gif_frames(path, max_texture_side)
        && !frames.is_empty()
    {
        let meta = PhotoMetadata::from_path(path);
        let ow = frames[0].width;
        let oh = frames[0].height;
        let has_transparency = sample_pbgra_has_transparency(&frames[0].pbgra);
        return Ok(DecodedImage {
            frames,
            original_width: ow,
            original_height: oh,
            metadata: meta,
            format,
            has_transparency,
            decoded_in_ms: start.elapsed().as_millis() as u64,
            is_preview: false,
        });
    }

    if ext == "webp"
        && let Ok(Some(frames)) = decode_animated_webp_frames(path, max_texture_side)
        && !frames.is_empty()
    {
        let meta = PhotoMetadata::from_path(path);
        let ow = frames[0].width;
        let oh = frames[0].height;
        let has_transparency = sample_pbgra_has_transparency(&frames[0].pbgra);
        return Ok(DecodedImage {
            frames,
            original_width: ow,
            original_height: oh,
            metadata: meta,
            format,
            has_transparency,
            decoded_in_ms: start.elapsed().as_millis() as u64,
            is_preview: false,
        });
    }

    // Ultra-fast native Windows WIC PBGRA path for HEIF/JXR and JPEG
    #[cfg(windows)]
    if (is_heif_ext(&ext) || is_jxr_ext(&ext) || matches!(ext.as_str(), "jpg" | "jpeg" | "jpe" | "jfif"))
        && let Ok(wic) = crate::wic::decode_with_wic_pbgra(path, None, false)
    {
        let meta = PhotoMetadata::from_path(path);
        let orient_applied = is_heif_ext(&ext);
        let (mut w, mut h, mut pbgra) = if !orient_applied && meta.orientation > 1 {
            apply_exif_orientation_pbgra(wic.width, wic.height, &wic.pixels, meta.orientation)
        } else {
            (wic.width, wic.height, wic.pixels)
        };
        let original_width = w;
        let original_height = h;
        if w > max_texture_side || h > max_texture_side {
            let (nw, nh, resized) = resize_pbgra_fit(w, h, &pbgra, max_texture_side);
            w = nw;
            h = nh;
            pbgra = resized;
        }
        return Ok(DecodedImage {
            frames: vec![DecodedFrame::from_pbgra(
                w,
                h,
                pbgra,
                Duration::from_millis(100),
                true,
            )],
            original_width,
            original_height,
            metadata: meta,
            format,
            has_transparency: false,
            decoded_in_ms: start.elapsed().as_millis() as u64,
            is_preview: false,
        });
    }

    let (metadata, mut img, orient_already_applied) = decode_static_dynamic(path, &ext, None)?;
    if !orient_already_applied {
        img = apply_exif_orientation(img, metadata.orientation);
    }

    let original_width = img.width();
    let original_height = img.height();

    if original_width > max_texture_side || original_height > max_texture_side {
        img = resize_dynamic_fit(img, max_texture_side);
    }

    let w = img.width();
    let h = img.height();
    let allow_alpha =
        !matches!(ext.as_str(), "jpg" | "jpeg" | "jpe" | "jfif" | "bmp") && !is_raw_ext(&ext);
    let (pbgra, has_transparency) = dynamic_to_pbgra(img, allow_alpha);

    Ok(DecodedImage {
        frames: vec![DecodedFrame::from_pbgra(
            w,
            h,
            pbgra,
            Duration::from_millis(100),
            true,
        )],
        original_width,
        original_height,
        metadata,
        format,
        has_transparency,
        decoded_in_ms: start.elapsed().as_millis() as u64,
        is_preview: false,
    })
}

pub fn decode_thumbnail(path: &Path, max_side: u32) -> Result<ThumbnailRgba, String> {
    let ext = ext_lower(path);

    // Fast path via Windows WIC scaler for JPEG/HEIC/HEIF/JXR/RAW
    #[cfg(windows)]
    if is_heif_ext(&ext)
        || is_jxr_ext(&ext)
        || is_raw_ext(&ext)
        || matches!(ext.as_str(), "jpg" | "jpeg" | "jpe" | "jfif")
    {
        if let Ok(wic) = crate::wic::decode_with_wic(path, Some(max_side * 2))
            && let Some(buf) = RgbaImage::from_raw(wic.width, wic.height, wic.rgba)
        {
            let mut img = DynamicImage::ImageRgba8(buf);
            if !is_heif_ext(&ext) {
                let meta = PhotoMetadata::from_path(path);
                img = apply_exif_orientation(img, meta.orientation);
            }
            let thumb = resize_fit_rgba(&img.to_rgba8(), max_side);
            let (w, h) = thumb.dimensions();
            let color_image =
                ColorImage::from_rgba_unmultiplied([w as usize, h as usize], thumb.as_raw());
            return Ok(ThumbnailRgba { color_image });
        }
    }

    // Fast path for RAW embedded preview if WIC failed or on non-Windows
    if is_raw_ext(&ext)
        && let Ok(img) = decode_raw_preview_with_rawler(path)
    {
        let meta = PhotoMetadata::from_path(path);
        let img = apply_exif_orientation(img, meta.orientation);
        let thumb = resize_fit_rgba(&img.to_rgba8(), max_side);
        let (w, h) = thumb.dimensions();
        let color_image =
            ColorImage::from_rgba_unmultiplied([w as usize, h as usize], thumb.as_raw());
        return Ok(ThumbnailRgba { color_image });
    }

    let (meta, mut img, orient_already_applied) =
        decode_static_dynamic(path, &ext, Some(max_side * 2))?;
    if !orient_already_applied {
        img = apply_exif_orientation(img, meta.orientation);
    }
    let thumb = resize_fit_rgba(&img.to_rgba8(), max_side);
    let (w, h) = thumb.dimensions();
    let color_image =
        ColorImage::from_rgba_unmultiplied([w as usize, h as usize], thumb.as_raw());
    Ok(ThumbnailRgba { color_image })
}

/// Returns `(PhotoMetadata, DynamicImage, orientation_already_applied)`.
fn decode_static_dynamic(
    path: &Path,
    ext: &str,
    target_hint: Option<u32>,
) -> Result<(PhotoMetadata, DynamicImage, bool), String> {
    match ext {
        "svg" | "svgz" => {
            let bytes = std::fs::read(path).map_err(|e| format!("SVG read error: {e}"))?;
            let meta = PhotoMetadata {
                orientation: 1,
                file_size: bytes.len() as u64,
                ..Default::default()
            };
            let img = decode_svg_bytes(path, &bytes, ext == "svgz", target_hint.unwrap_or(1600))?;
            Ok((meta, img, true))
        }
        "jxl" => {
            let bytes = std::fs::read(path).map_err(|e| format!("JXL read error: {e}"))?;
            let meta = PhotoMetadata::from_bytes(&bytes);
            let img = decode_jxl_bytes(&bytes)?;
            Ok((meta, img, true))
        }
        "avif" => {
            let bytes = std::fs::read(path).map_err(|e| format!("AVIF read error: {e}"))?;
            let meta = PhotoMetadata::from_bytes(&bytes);
            match decode_avif_bytes(&bytes) {
                Ok(img) => Ok((meta, img, true)),
                Err(pure_err) => {
                    #[cfg(windows)]
                    {
                        if let Ok(img) = decode_wic_as_dynamic(path, target_hint) {
                            return Ok((meta, img, true));
                        }
                    }
                    Err(pure_err)
                }
            }
        }
        e if is_heif_ext(e) || is_jxr_ext(e) => {
            let meta = PhotoMetadata::from_path(path);
            #[cfg(windows)]
            {
                let img = decode_wic_as_dynamic(path, target_hint)?;
                Ok((meta, img, is_heif_ext(e)))
            }
            #[cfg(not(windows))]
            {
                let _ = meta;
                Err(format!("Format .{e} requires Windows WIC codecs"))
            }
        }
        e if is_raw_ext(e) => {
            let meta = PhotoMetadata::from_path(path);
            #[cfg(windows)]
            {
                if let Ok(img) = decode_wic_as_dynamic(path, target_hint) {
                    return Ok((meta, img, false));
                }
            }
            let img = decode_raw_with_rawler(path)?;
            Ok((meta, img, false))
        }
        _ => {
            let bytes = std::fs::read(path).map_err(|e| format!("Dosya okunamadı: {e}"))?;
            let meta = PhotoMetadata::from_bytes(&bytes);

            if let Ok(reader) = ImageReader::new(Cursor::new(&bytes)).with_guessed_format()
                && let Ok(img) = reader.decode()
            {
                return Ok((meta, img, false));
            }
            #[cfg(windows)]
            {
                if let Ok(img) = decode_wic_as_dynamic(path, target_hint) {
                    return Ok((meta, img, false));
                }
            }
            Err(format!("Desteklenmeyen veya bozuk görüntü: {}", path.display()))
        }
    }
}

#[cfg(windows)]
fn decode_wic_as_dynamic(path: &Path, max_side: Option<u32>) -> Result<DynamicImage, String> {
    let wic = crate::wic::decode_with_wic(path, max_side)?;
    RgbaImage::from_raw(wic.width, wic.height, wic.rgba)
        .map(DynamicImage::ImageRgba8)
        .ok_or_else(|| "WIC pixel buffer mismatch".to_string())
}

fn decode_gif_frames(path: &Path, max_texture_side: u32) -> Result<Vec<DecodedFrame>, String> {
    let file = File::open(path).map_err(|e| format!("GIF open error: {e}"))?;
    let decoder = GifDecoder::new(BufReader::new(file)).map_err(|e| format!("GIF error: {e}"))?;
    collect_animation_frames(decoder.into_frames(), max_texture_side)
}

fn decode_animated_webp_frames(
    path: &Path,
    max_texture_side: u32,
) -> Result<Option<Vec<DecodedFrame>>, String> {
    let file = File::open(path).map_err(|e| format!("WebP open error: {e}"))?;
    let decoder =
        WebPDecoder::new(BufReader::new(file)).map_err(|e| format!("WebP error: {e}"))?;
    if !decoder.has_animation() {
        return Ok(None);
    }
    let frames = collect_animation_frames(decoder.into_frames(), max_texture_side)?;
    Ok(Some(frames))
}

fn collect_animation_frames(
    frames_iter: image::Frames<'_>,
    max_texture_side: u32,
) -> Result<Vec<DecodedFrame>, String> {
    const MAX_FRAMES: usize = 360;
    const MAX_ANIM_BYTES: usize = 280 * 1024 * 1024;

    let mut out = Vec::new();
    let mut total_bytes = 0usize;

    for (idx, frame_res) in frames_iter.take(MAX_FRAMES).enumerate() {
        let frame = frame_res.map_err(|e| format!("Frame decode error: {e}"))?;
        let (numer, denom) = frame.delay().numer_denom_ms();
        let ms = if denom == 0 { 100 } else { numer / denom };
        let delay = Duration::from_millis(if ms < 16 { 80 } else { ms as u64 });

        let mut img = DynamicImage::ImageRgba8(frame.into_buffer());
        if img.width() > max_texture_side || img.height() > max_texture_side {
            img = resize_dynamic_fit(img, max_texture_side);
        }

        let w = img.width();
        let h = img.height();
        let (pbgra, _) = dynamic_to_pbgra(img, true);
        total_bytes += pbgra.len() * 4;
        out.push(DecodedFrame::from_pbgra(w, h, pbgra, delay, idx == 0));
        if total_bytes > MAX_ANIM_BYTES {
            break;
        }
    }
    Ok(out)
}

fn decode_avif_bytes(bytes: &[u8]) -> Result<DynamicImage, String> {
    let avif = oxideav_avif::decode(bytes).map_err(|e| format!("AVIF decode error: {e}"))?;
    let w = avif.width();
    let h = avif.height();
    let rgba = avif.to_rgba8();
    RgbaImage::from_raw(w, h, rgba)
        .map(DynamicImage::ImageRgba8)
        .ok_or_else(|| "AVIF buffer size mismatch".to_string())
}

fn decode_jxl_bytes(bytes: &[u8]) -> Result<DynamicImage, String> {
    let mut image = jxl_oxide::JxlImage::builder()
        .read(Cursor::new(bytes))
        .map_err(|e| format!("JXL parse error: {e}"))?;
    image.set_cms(jxl_oxide::Moxcms);

    let render = image
        .render_frame(0)
        .map_err(|e| format!("JXL render error: {e}"))?;
    let fb = render.image_all_channels();
    let w = fb.width() as u32;
    let h = fb.height() as u32;
    let ch = fb.channels();
    let buf = fb.buf();

    let mut rgba = Vec::with_capacity((w as usize) * (h as usize) * 4);
    let to_u8 = |v: f32| -> u8 { (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u8 };

    match ch {
        1 => {
            for &g in buf {
                let u = to_u8(g);
                rgba.extend_from_slice(&[u, u, u, 255]);
            }
        }
        2 => {
            for px in buf.chunks_exact(2) {
                let u = to_u8(px[0]);
                let a = to_u8(px[1]);
                rgba.extend_from_slice(&[u, u, u, a]);
            }
        }
        3 => {
            for px in buf.chunks_exact(3) {
                rgba.extend_from_slice(&[to_u8(px[0]), to_u8(px[1]), to_u8(px[2]), 255]);
            }
        }
        _ => {
            for px in buf.chunks_exact(ch) {
                rgba.extend_from_slice(&[
                    to_u8(px[0]),
                    to_u8(px[1]),
                    to_u8(px[2]),
                    to_u8(px[3]),
                ]);
            }
        }
    }

    RgbaImage::from_raw(w, h, rgba)
        .map(DynamicImage::ImageRgba8)
        .ok_or_else(|| "JXL buffer size mismatch".to_string())
}

fn decode_svg_bytes(
    path: &Path,
    raw: &[u8],
    is_gzipped: bool,
    target_max_side: u32,
) -> Result<DynamicImage, String> {
    let decompressed;
    let data = if is_gzipped {
        let mut gz = flate2::read::GzDecoder::new(Cursor::new(raw));
        let mut out = Vec::new();
        gz.read_to_end(&mut out)
            .map_err(|e| format!("SVGZ decompress error: {e}"))?;
        decompressed = out;
        decompressed.as_slice()
    } else {
        raw
    };

    let mut opt = resvg::usvg::Options::default();
    if let Some(parent) = path.parent() {
        opt.resources_dir = Some(parent.to_path_buf());
    }
    opt.fontdb_mut().load_system_fonts();

    let tree =
        resvg::usvg::Tree::from_data(data, &opt).map_err(|e| format!("SVG parse error: {e}"))?;
    let svg_size = tree.size();
    let sw = svg_size.width().max(1.0);
    let sh = svg_size.height().max(1.0);
    let max_dim = sw.max(sh);

    let scale = if target_max_side <= 512 {
        target_max_side as f32 / max_dim
    } else {
        (1600.0 / max_dim).clamp(1.0, 8.0)
    };

    let pw = ((sw * scale).round() as u32).clamp(1, 4096);
    let ph = ((sh * scale).round() as u32).clamp(1, 4096);

    let mut pixmap = resvg::tiny_skia::Pixmap::new(pw, ph)
        .ok_or_else(|| "SVG pixmap allocation failed".to_string())?;
    let ts = resvg::tiny_skia::Transform::from_scale(pw as f32 / sw, ph as f32 / sh);
    resvg::render(&tree, ts, &mut pixmap.as_mut());

    let mut rgba = pixmap.take();
    for px in rgba.chunks_exact_mut(4) {
        let a = px[3];
        if a > 0 && a < 255 {
            let af = a as f32 / 255.0;
            px[0] = ((px[0] as f32 / af).min(255.0)) as u8;
            px[1] = ((px[1] as f32 / af).min(255.0)) as u8;
            px[2] = ((px[2] as f32 / af).min(255.0)) as u8;
        }
    }

    RgbaImage::from_raw(pw, ph, rgba)
        .map(DynamicImage::ImageRgba8)
        .ok_or_else(|| "SVG buffer mismatch".to_string())
}

fn decode_raw_preview_with_rawler(path: &Path) -> Result<DynamicImage, String> {
    use rawler::decoders::RawDecodeParams;
    use rawler::rawsource::RawSource;

    let rawfile = RawSource::new(path).map_err(|e| format!("RAW open: {e}"))?;
    let decoder = rawler::get_decoder(&rawfile).map_err(|e| format!("RAW decoder: {e}"))?;
    let params = RawDecodeParams::default();

    if let Ok(Some(img)) = decoder.preview_image(&rawfile, &params) {
        return Ok(img);
    }
    if let Ok(Some(img)) = decoder.full_image(&rawfile, &params) {
        return Ok(img);
    }
    Err("No embedded preview in RAW".to_string())
}

fn decode_raw_with_rawler(path: &Path) -> Result<DynamicImage, String> {
    use rawler::decoders::RawDecodeParams;
    use rawler::rawsource::RawSource;

    let rawfile = RawSource::new(path).map_err(|e| format!("RAW open: {e}"))?;
    let decoder = rawler::get_decoder(&rawfile).map_err(|e| format!("RAW decoder: {e}"))?;
    let params = RawDecodeParams::default();

    if let Ok(Some(img)) = decoder.full_image(&rawfile, &params) {
        return Ok(img);
    }
    if let Ok(Some(img)) = decoder.preview_image(&rawfile, &params) {
        return Ok(img);
    }

    let raw_img = decoder
        .raw_image(&rawfile, &params, false)
        .map_err(|e| format!("RAW sensor decode: {e}"))?;
    let w = raw_img.width as u32;
    let h = raw_img.height as u32;
    let mut rgb = vec![0u8; (w as usize) * (h as usize) * 3];
    if let rawler::RawImageData::Integer(samples) = &raw_img.data {
        let max_val = samples.iter().copied().max().unwrap_or(1).max(1) as f32;
        for (i, &s) in samples.iter().take((w as usize) * (h as usize)).enumerate() {
            let v = ((s as f32 / max_val).powf(1.0 / 2.2) * 255.0).clamp(0.0, 255.0) as u8;
            rgb[i * 3] = v;
            rgb[i * 3 + 1] = v;
            rgb[i * 3 + 2] = v;
        }
    }
    image::RgbImage::from_raw(w, h, rgb)
        .map(DynamicImage::ImageRgb8)
        .ok_or_else(|| "RAW buffer mismatch".to_string())
}

/// Converts a DynamicImage directly into premultiplied `0xAARRGGBB` (`[B, G, R, A]`) pixels.
fn dynamic_to_pbgra(img: DynamicImage, allow_alpha: bool) -> (Vec<u32>, bool) {
    match img {
        DynamicImage::ImageRgb8(rgb) => {
            let raw = rgb.into_raw();
            let pixels = raw
                .chunks_exact(3)
                .map(|c| 0xFF00_0000 | ((c[0] as u32) << 16) | ((c[1] as u32) << 8) | (c[2] as u32))
                .collect();
            (pixels, false)
        }
        DynamicImage::ImageLuma8(gray) => {
            let pixels = gray
                .into_raw()
                .into_iter()
                .map(|v| {
                    let g = v as u32;
                    0xFF00_0000 | (g << 16) | (g << 8) | g
                })
                .collect();
            (pixels, false)
        }
        other => {
            let rgba = other.to_rgba8();
            let raw = rgba.into_raw();
            let has_alpha = allow_alpha && sample_rgba_has_transparency(&raw);
            if !has_alpha {
                let pixels = raw
                    .chunks_exact(4)
                    .map(|p| {
                        0xFF00_0000 | ((p[0] as u32) << 16) | ((p[1] as u32) << 8) | (p[2] as u32)
                    })
                    .collect();
                (pixels, false)
            } else {
                let pixels = raw
                    .chunks_exact(4)
                    .map(|p| pack_pbgra(p[0], p[1], p[2], p[3]))
                    .collect();
                (pixels, true)
            }
        }
    }
}

fn pbgra_to_color_image(w: u32, h: u32, pbgra: &[u32]) -> ColorImage {
    let pixels = pbgra
        .iter()
        .map(|&px| {
            let a = (px >> 24) as u8;
            let r = (px >> 16) as u8;
            let g = (px >> 8) as u8;
            let b = px as u8;
            Color32::from_rgba_premultiplied(r, g, b, a)
        })
        .collect();
    ColorImage::new([w as usize, h as usize], pixels)
}

fn apply_exif_orientation(img: DynamicImage, orientation: u16) -> DynamicImage {
    match orientation {
        2 => img.fliph(),
        3 => img.rotate180(),
        4 => img.flipv(),
        5 => img.rotate90().fliph(),
        6 => img.rotate90(),
        7 => img.rotate270().fliph(),
        8 => img.rotate270(),
        _ => img,
    }
}

fn apply_exif_orientation_pbgra(
    w: u32,
    h: u32,
    src: &[u32],
    orientation: u16,
) -> (u32, u32, Vec<u32>) {
    let wu = w as usize;
    let hu = h as usize;
    let swap = matches!(orientation, 5..=8);
    let (dw, dh) = if swap { (hu, wu) } else { (wu, hu) };
    let mut dst = vec![0u32; dw * dh];

    for y in 0..hu {
        for x in 0..wu {
            let px = src[y * wu + x];
            let (dx, dy) = match orientation {
                2 => (wu - 1 - x, y),
                3 => (wu - 1 - x, hu - 1 - y),
                4 => (x, hu - 1 - y),
                5 => (y, x),
                6 => (hu - 1 - y, x),
                7 => (hu - 1 - y, wu - 1 - x),
                8 => (y, wu - 1 - x),
                _ => (x, y),
            };
            dst[dy * dw + dx] = px;
        }
    }
    (dw as u32, dh as u32, dst)
}

fn resize_pbgra_fit(w: u32, h: u32, src: &[u32], max_side: u32) -> (u32, u32, Vec<u32>) {
    if w <= max_side && h <= max_side {
        return (w, h, src.to_vec());
    }
    let scale = max_side as f64 / w.max(h) as f64;
    let nw = ((w as f64 * scale).round() as u32).max(1);
    let nh = ((h as f64 * scale).round() as u32).max(1);

    let sw = w as usize;
    let sh = h as usize;
    let dw = nw as usize;
    let dh = nh as usize;
    let mut dst = vec![0u32; dw * dh];

    let x_step = (sw << 16) / dw.max(1);
    let y_step = (sh << 16) / dh.max(1);

    for dy in 0..dh {
        let sy_fp = dy * y_step + (y_step >> 1);
        let sy0 = (sy_fp >> 16).min(sh - 1);
        let sy1 = (sy0 + 1).min(sh - 1);
        let fy = ((sy_fp >> 8) & 0xFF) as u32;
        let ify = 256 - fy;

        let row0 = &src[sy0 * sw..(sy0 + 1) * sw];
        let row1 = &src[sy1 * sw..(sy1 + 1) * sw];
        let drow = &mut dst[dy * dw..(dy + 1) * dw];

        for (dx, out) in drow.iter_mut().enumerate() {
            let sx_fp = dx * x_step + (x_step >> 1);
            let sx0 = (sx_fp >> 16).min(sw - 1);
            let sx1 = (sx0 + 1).min(sw - 1);
            let fx = ((sx_fp >> 8) & 0xFF) as u32;
            let ifx = 256 - fx;

            let p00 = row0[sx0];
            let p10 = row0[sx1];
            let p01 = row1[sx0];
            let p11 = row1[sx1];

            let w00 = (ifx * ify) >> 8;
            let w10 = (fx * ify) >> 8;
            let w01 = (ifx * fy) >> 8;
            let w11 = 256 - w00 - w10 - w01;

            *out = bilerp_pbgra(p00, p10, p01, p11, w00, w10, w01, w11);
        }
    }

    (nw, nh, dst)
}

#[inline(always)]
fn bilerp_pbgra(
    p00: u32,
    p10: u32,
    p01: u32,
    p11: u32,
    w00: u32,
    w10: u32,
    w01: u32,
    w11: u32,
) -> u32 {
    // Weights sum to 256, so max channel sum is 255*256 = 0xFF00 (no bleed into bit 16, fits in u32).
    let rb00 = p00 & 0x00FF_00FF;
    let rb10 = p10 & 0x00FF_00FF;
    let rb01 = p01 & 0x00FF_00FF;
    let rb11 = p11 & 0x00FF_00FF;
    let rb = ((rb00 * w00 + rb10 * w10 + rb01 * w01 + rb11 * w11) >> 8) & 0x00FF_00FF;

    let ag00 = (p00 >> 8) & 0x00FF_00FF;
    let ag10 = (p10 >> 8) & 0x00FF_00FF;
    let ag01 = (p01 >> 8) & 0x00FF_00FF;
    let ag11 = (p11 >> 8) & 0x00FF_00FF;
    let ag = ((ag00 * w00 + ag10 * w10 + ag01 * w01 + ag11 * w11) >> 8) & 0x00FF_00FF;

    rb | (ag << 8)
}

fn resize_dynamic_fit(img: DynamicImage, max_side: u32) -> DynamicImage {
    let (w, h) = (img.width(), img.height());
    if w <= max_side && h <= max_side {
        return img;
    }
    let scale = max_side as f64 / w.max(h) as f64;
    let nw = ((w as f64 * scale).round() as u32).max(1);
    let nh = ((h as f64 * scale).round() as u32).max(1);
    img.resize_exact(nw, nh, FilterType::Triangle)
}

fn resize_fit_rgba(rgba: &RgbaImage, max_side: u32) -> RgbaImage {
    let (w, h) = rgba.dimensions();
    if w <= max_side && h <= max_side {
        return rgba.clone();
    }
    let scale = max_side as f64 / w.max(h) as f64;
    let nw = ((w as f64 * scale).round() as u32).max(1);
    let nh = ((h as f64 * scale).round() as u32).max(1);
    image::imageops::resize(rgba, nw, nh, FilterType::Triangle)
}

fn sample_rgba_has_transparency(rgba: &[u8]) -> bool {
    for px in rgba.chunks_exact(4).step_by(17) {
        if px[3] < 252 {
            return true;
        }
    }
    false
}

fn sample_pbgra_has_transparency(pbgra: &[u32]) -> bool {
    for &px in pbgra.iter().step_by(17) {
        if (px >> 24) < 252 {
            return true;
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use flate2::Compression;
    use flate2::write::GzEncoder;
    use std::io::Write;

    #[test]
    fn decode_modern_and_classic_formats() {
        let dir = std::env::temp_dir().join(format!("picasso_dec_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let mut img = RgbaImage::new(64, 48);
        for (x, y, px) in img.enumerate_pixels_mut() {
            *px = image::Rgba([(x * 4) as u8, (y * 5) as u8, 200, 255]);
        }
        let dyn_img = DynamicImage::ImageRgba8(img.clone());

        let png_path = dir.join("sample.png");
        dyn_img.save(&png_path).unwrap();
        let jpg_path = dir.join("sample.jpg");
        dyn_img.to_rgb8().save(&jpg_path).unwrap();
        let webp_path = dir.join("sample.webp");
        dyn_img.save(&webp_path).unwrap();
        let qoi_path = dir.join("sample.qoi");
        dyn_img.save(&qoi_path).unwrap();

        for p in [&png_path, &jpg_path, &webp_path, &qoi_path] {
            let decoded = decode_full_image(p, 8192).expect("decode failed");
            assert_eq!((decoded.original_width, decoded.original_height), (64, 48));
            assert_eq!(decoded.frames.len(), 1);
            assert_eq!((decoded.frames[0].width, decoded.frames[0].height), (64, 48));
            assert_eq!(decoded.frames[0].pbgra.len(), 64 * 48);
            let thumb = decode_thumbnail(p, 32).expect("thumb failed");
            assert_eq!(thumb.color_image.size, [32, 24]);
        }

        let gif_path = dir.join("anim.gif");
        {
            let file = File::create(&gif_path).unwrap();
            let mut enc = image::codecs::gif::GifEncoder::new(file);
            let f1 = image::Frame::new(img.clone());
            let mut img2 = img.clone();
            img2.put_pixel(0, 0, image::Rgba([0, 0, 0, 255]));
            let f2 = image::Frame::new(img2);
            enc.encode_frames([f1, f2]).unwrap();
        }
        let gif_dec = decode_full_image(&gif_path, 8192).expect("gif decode failed");
        assert_eq!(gif_dec.frames.len(), 2);

        let svg_data = br##"<svg xmlns="http://www.w3.org/2000/svg" width="120" height="80"><rect width="120" height="80" fill="#38bdf8"/></svg>"##;
        let svg_path = dir.join("icon.svg");
        std::fs::write(&svg_path, svg_data).unwrap();
        let svg_dec = decode_full_image(&svg_path, 8192).expect("svg decode failed");
        assert!(svg_dec.original_width > 0 && svg_dec.original_height > 0);

        let svgz_path = dir.join("icon.svgz");
        {
            let mut gz = GzEncoder::new(Vec::new(), Compression::default());
            gz.write_all(svg_data).unwrap();
            std::fs::write(&svgz_path, gz.finish().unwrap()).unwrap();
        }
        let svgz_dec = decode_full_image(&svgz_path, 8192).expect("svgz decode failed");
        assert_eq!(svgz_dec.original_width, svg_dec.original_width);

        let avif_bytes = oxideav_avif::encode_rgba8(
            64,
            48,
            img.as_raw(),
            &oxideav_avif::EncodeOptions::default().with_quality(80),
        )
        .expect("avif encode failed");
        let avif_path = dir.join("modern.avif");
        std::fs::write(&avif_path, avif_bytes).unwrap();
        let avif_dec = decode_full_image(&avif_path, 8192).expect("avif decode failed");
        assert_eq!((avif_dec.original_width, avif_dec.original_height), (64, 48));

        #[cfg(windows)]
        {
            let wic_res = crate::wic::decode_with_wic_pbgra(&png_path, Some(32), true)
                .expect("WIC PBGRA decode failed");
            assert_eq!((wic_res.width, wic_res.height), (32, 24));
            assert_eq!((wic_res.original_width, wic_res.original_height), (64, 48));
            assert_eq!(wic_res.pixels.len(), 32 * 24);
        }

        let _ = std::fs::remove_dir_all(&dir);
    }
}
