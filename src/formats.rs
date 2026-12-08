use std::path::{Path, PathBuf};

/// All image extensions supported by Picasso (lowercase, without leading dot).
pub const SUPPORTED_EXTENSIONS: &[&str] = &[
    // Classic raster
    "jpg", "jpeg", "jpe", "jfif", "png", "gif", "bmp", "tif", "tiff", "ico", "tga", "pbm", "pgm",
    "ppm", "pam", "pnm", "qoi", "exr", "hdr", "dds", "ff",
    // Modern web & mobile
    "webp", "avif", "heic", "heif", "hif", "jxl", "svg", "svgz", "jxr", "wdp", "hdp",
    // Camera RAW
    "dng", "cr2", "cr3", "nef", "nrw", "arw", "srf", "sr2", "raf", "orf", "rw2", "pef", "srw",
    "erf", "mrw", "3fr", "rwl", "dcr", "kdc", "mos", "mef", "x3f",
];

pub const RAW_EXTENSIONS: &[&str] = &[
    "dng", "cr2", "cr3", "nef", "nrw", "arw", "srf", "sr2", "raf", "orf", "rw2", "pef", "srw",
    "erf", "mrw", "3fr", "rwl", "dcr", "kdc", "mos", "mef", "x3f",
];

pub fn ext_lower(path: &Path) -> String {
    path.extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default()
}

pub fn is_supported_image(path: &Path) -> bool {
    if !path.is_file() {
        return false;
    }
    let ext = ext_lower(path);
    SUPPORTED_EXTENSIONS.contains(&ext.as_str())
}

pub fn is_raw_ext(ext: &str) -> bool {
    RAW_EXTENSIONS.contains(&ext)
}

pub fn is_heif_ext(ext: &str) -> bool {
    matches!(ext, "heic" | "heif" | "hif")
}

pub fn is_jxr_ext(ext: &str) -> bool {
    matches!(ext, "jxr" | "wdp" | "hdp")
}

pub fn format_label(path: &Path) -> String {
    let ext = ext_lower(path);
    match ext.as_str() {
        "jpeg" | "jpg" | "jpe" | "jfif" => "JPEG".to_string(),
        "tif" | "tiff" => "TIFF".to_string(),
        "svgz" => "SVGZ".to_string(),
        "" => "IMG".to_string(),
        other => other.to_ascii_uppercase(),
    }
}

/// Returns a short micro-badge only for modern, animated, vector, HDR, or RAW formats
/// so the filmstrip stays clean while highlighting format diversity.
pub fn filmstrip_badge(path: &Path) -> Option<&'static str> {
    let ext = ext_lower(path);
    match ext.as_str() {
        "heic" | "heif" | "hif" => Some("HEIC"),
        "avif" => Some("AVIF"),
        "jxl" => Some("JXL"),
        "webp" => Some("WEBP"),
        "gif" => Some("GIF"),
        "svg" | "svgz" => Some("SVG"),
        "exr" | "hdr" => Some("HDR"),
        "qoi" => Some("QOI"),
        "jxr" | "wdp" | "hdp" => Some("JXR"),
        e if is_raw_ext(e) => Some("RAW"),
        _ => None,
    }
}

/// Scans the given folder for all supported image files using directory-entry
/// metadata (avoiding extra per-file stat syscalls), sorted naturally by filename.
pub fn scan_folder_images(folder: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(folder) else {
        return Vec::new();
    };
    let mut files: Vec<PathBuf> = entries
        .filter_map(|res| res.ok())
        .filter_map(|entry| {
            let ft = entry.file_type().ok()?;
            if !ft.is_file() && !ft.is_symlink() {
                return None;
            }
            let path = entry.path();
            let ext = ext_lower(&path);
            if SUPPORTED_EXTENSIONS.contains(&ext.as_str()) {
                Some(path)
            } else {
                None
            }
        })
        .collect();

    files.sort_by(|a, b| {
        let an = a
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or_default();
        let bn = b
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or_default();
        natord::compare_ignore_case(an, bn).then_with(|| a.cmp(b))
    });
    files
}

pub fn format_file_size(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = KB * 1024.0;
    const GB: f64 = MB * 1024.0;
    let b = bytes as f64;
    if b >= GB {
        format!("{:.2} GB", b / GB)
    } else if b >= MB {
        format!("{:.1} MB", b / MB)
    } else if b >= KB {
        format!("{:.0} KB", b / KB)
    } else {
        format!("{bytes} B")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn natural_sort_and_filtering() {
        let dir = std::env::temp_dir().join(format!("picasso_fmt_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        for name in [
            "img10.jpg",
            "img2.jpg",
            "img1.png",
            "photo.heic",
            "modern.avif",
            "vector.svgz",
            "notes.txt",
            "video.mp4",
        ] {
            std::fs::write(dir.join(name), b"x").unwrap();
        }

        let found = scan_folder_images(&dir);
        let names: Vec<String> = found
            .iter()
            .filter_map(|p| p.file_name().and_then(|n| n.to_str()).map(String::from))
            .collect();

        assert_eq!(
            names,
            vec![
                "img1.png",
                "img2.jpg",
                "img10.jpg",
                "modern.avif",
                "photo.heic",
                "vector.svgz",
            ]
        );

        assert!(is_supported_image(&dir.join("img1.png")));
        assert!(!is_supported_image(&dir.join("notes.txt")));
        assert_eq!(filmstrip_badge(&dir.join("photo.heic")), Some("HEIC"));
        assert_eq!(filmstrip_badge(&dir.join("modern.avif")), Some("AVIF"));
        assert_eq!(filmstrip_badge(&dir.join("raw.CR3")), Some("RAW"));
        assert_eq!(filmstrip_badge(&dir.join("img1.png")), None);

        let _ = std::fs::remove_dir_all(&dir);
    }
}
