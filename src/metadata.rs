use exif::{In, Reader, Tag, Value};
use std::fs::File;
use std::io::{BufReader, Cursor};
use std::path::Path;

#[derive(Clone, Debug, Default)]
pub struct PhotoMetadata {
    pub orientation: u16,
    pub file_size: u64,
    pub camera: Option<String>,
    pub lens: Option<String>,
    pub focal_length: Option<String>,
    pub aperture: Option<String>,
    pub shutter: Option<String>,
    pub iso: Option<String>,
    pub date_taken: Option<String>,
    pub software: Option<String>,
}

impl PhotoMetadata {
    pub fn from_path(path: &Path) -> Self {
        let file_size = std::fs::metadata(path).map(|m| m.len()).unwrap_or(0);
        let Ok(file) = File::open(path) else {
            return Self {
                orientation: 1,
                file_size,
                ..Default::default()
            };
        };
        let mut reader = BufReader::new(file);
        Self::from_reader(&mut reader, file_size)
    }

    pub fn from_bytes(bytes: &[u8]) -> Self {
        let mut cursor = Cursor::new(bytes);
        Self::from_reader(&mut cursor, bytes.len() as u64)
    }

    fn from_reader<R: std::io::BufRead + std::io::Seek>(reader: &mut R, file_size: u64) -> Self {
        let mut meta = Self {
            orientation: 1,
            file_size,
            ..Default::default()
        };

        let Ok(exif_data) = Reader::new().read_from_container(reader) else {
            return meta;
        };

        if let Some(field) = exif_data.get_field(Tag::Orientation, In::PRIMARY)
            && let Some(val) = field.value.get_uint(0)
        {
            meta.orientation = val as u16;
        }

        let make = get_trimmed_string(&exif_data, Tag::Make);
        let model = get_trimmed_string(&exif_data, Tag::Model);
        meta.camera = match (make, model) {
            (Some(mk), Some(md)) => {
                if md.to_ascii_lowercase().starts_with(&mk.to_ascii_lowercase()) {
                    Some(md)
                } else {
                    Some(format!("{mk} {md}"))
                }
            }
            (None, Some(md)) => Some(md),
            (Some(mk), None) => Some(mk),
            (None, None) => None,
        };

        meta.lens = get_trimmed_string(&exif_data, Tag::LensModel);

        if let Some(field) = exif_data.get_field(Tag::FocalLength, In::PRIMARY) {
            meta.focal_length = Some(format!(
                "{}",
                field.display_value().with_unit(&exif_data)
            ));
        }

        if let Some(field) = exif_data.get_field(Tag::FNumber, In::PRIMARY) {
            meta.aperture = Some(format!("{}", field.display_value().with_unit(&exif_data)));
        }

        if let Some(field) = exif_data.get_field(Tag::ExposureTime, In::PRIMARY) {
            meta.shutter = Some(format!("{}", field.display_value().with_unit(&exif_data)));
        }

        if let Some(field) = exif_data.get_field(Tag::PhotographicSensitivity, In::PRIMARY)
            && let Some(iso) = field.value.get_uint(0)
        {
            meta.iso = Some(format!("ISO {iso}"));
        }

        meta.date_taken = get_trimmed_string(&exif_data, Tag::DateTimeOriginal)
            .or_else(|| get_trimmed_string(&exif_data, Tag::DateTime));

        meta.software = get_trimmed_string(&exif_data, Tag::Software);
        meta
    }

    pub fn exposure_summary(&self) -> Option<String> {
        let mut parts = Vec::new();
        if let Some(v) = &self.focal_length {
            parts.push(v.clone());
        }
        if let Some(v) = &self.aperture {
            parts.push(v.clone());
        }
        if let Some(v) = &self.shutter {
            parts.push(v.clone());
        }
        if let Some(v) = &self.iso {
            parts.push(v.clone());
        }
        if parts.is_empty() {
            None
        } else {
            Some(parts.join("  •  "))
        }
    }
}

fn get_trimmed_string(exif_data: &exif::Exif, tag: Tag) -> Option<String> {
    let field = exif_data.get_field(tag, In::PRIMARY)?;
    match &field.value {
        Value::Ascii(vec) => {
            let s: String = vec
                .iter()
                .filter_map(|bytes| std::str::from_utf8(bytes).ok())
                .collect::<Vec<_>>()
                .join(" ");
            let trimmed = s.trim_matches(|c: char| c.is_whitespace() || c == '\0');
            if trimmed.is_empty() {
                None
            } else {
                Some(trimmed.to_string())
            }
        }
        _ => {
            let s = field.display_value().to_string();
            let trimmed = s.trim_matches(|c: char| c.is_whitespace() || c == '"');
            if trimmed.is_empty() {
                None
            } else {
                Some(trimmed.to_string())
            }
        }
    }
}
