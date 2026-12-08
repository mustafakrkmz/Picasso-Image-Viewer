#[cfg(windows)]
use std::path::Path;

#[cfg(windows)]
pub struct WicRgba {
    pub width: u32,
    pub height: u32,
    #[allow(dead_code)]
    pub original_width: u32,
    #[allow(dead_code)]
    pub original_height: u32,
    pub rgba: Vec<u8>,
}

#[cfg(windows)]
pub struct WicPbgra {
    pub width: u32,
    pub height: u32,
    pub original_width: u32,
    pub original_height: u32,
    pub pixels: Vec<u32>,
}

#[cfg(windows)]
pub fn decode_with_wic(path: &Path, max_side: Option<u32>) -> Result<WicRgba, String> {
    use windows::Win32::Graphics::Imaging::{
        GUID_WICPixelFormat32bppRGBA, WICBitmapInterpolationModeFant,
    };

    let (w, h, ow, oh, mut bytes) = decode_wic_raw(
        path,
        max_side,
        &GUID_WICPixelFormat32bppRGBA,
        WICBitmapInterpolationModeFant,
    )?;
    let _ = &mut bytes;
    Ok(WicRgba {
        width: w,
        height: h,
        original_width: ow,
        original_height: oh,
        rgba: bytes,
    })
}

#[cfg(windows)]
pub fn decode_with_wic_pbgra(
    path: &Path,
    max_side: Option<u32>,
    fast_scaler: bool,
) -> Result<WicPbgra, String> {
    use windows::Win32::Graphics::Imaging::{
        GUID_WICPixelFormat32bppPBGRA, WICBitmapInterpolationModeFant,
        WICBitmapInterpolationModeLinear,
    };

    let mode = if fast_scaler {
        WICBitmapInterpolationModeLinear
    } else {
        WICBitmapInterpolationModeFant
    };

    let (w, h, ow, oh, bytes) =
        decode_wic_raw(path, max_side, &GUID_WICPixelFormat32bppPBGRA, mode)?;

    // Reinterpret aligned 4-byte PBGRA bytes as Vec<u32> cleanly.
    let mut pixels = vec![0u32; (w as usize) * (h as usize)];
    unsafe {
        std::ptr::copy_nonoverlapping(
            bytes.as_ptr(),
            pixels.as_mut_ptr().cast::<u8>(),
            pixels.len() * 4,
        );
    }

    Ok(WicPbgra {
        width: w,
        height: h,
        original_width: ow,
        original_height: oh,
        pixels,
    })
}

#[cfg(windows)]
fn decode_wic_raw(
    path: &Path,
    max_side: Option<u32>,
    pixel_format: &windows::core::GUID,
    interp_mode: windows::Win32::Graphics::Imaging::WICBitmapInterpolationMode,
) -> Result<(u32, u32, u32, u32, Vec<u8>), String> {
    use windows::Win32::Foundation::{GENERIC_READ, RPC_E_CHANGED_MODE};
    use windows::Win32::Graphics::Imaging::{
        CLSID_WICImagingFactory, IWICBitmapSource, IWICImagingFactory, WICBitmapDitherTypeNone,
        WICBitmapPaletteTypeMedianCut, WICDecodeMetadataCacheOnDemand,
    };
    use windows::Win32::System::Com::{
        CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx,
    };
    use windows::core::{HSTRING, Interface};

    thread_local! {
        static COM_INIT: bool = unsafe {
            let hr = CoInitializeEx(None, COINIT_MULTITHREADED);
            hr.is_ok() || hr == RPC_E_CHANGED_MODE
        };
    }

    let ok = COM_INIT.with(|&v| v);
    if !ok {
        return Err("COM initialization failed".to_string());
    }

    unsafe {
        let factory: IWICImagingFactory =
            CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)
                .map_err(|e| format!("WIC factory error: {e}"))?;

        let wide_path = HSTRING::from(path.as_os_str());
        let decoder = factory
            .CreateDecoderFromFilename(
                &wide_path,
                None,
                GENERIC_READ,
                WICDecodeMetadataCacheOnDemand,
            )
            .map_err(|e| format!("WIC open error: {e}"))?;

        let frame = decoder
            .GetFrame(0)
            .map_err(|e| format!("WIC frame error: {e}"))?;

        let mut source: IWICBitmapSource = frame
            .cast()
            .map_err(|e| format!("WIC source cast error: {e}"))?;

        let mut w = 0u32;
        let mut h = 0u32;
        source
            .GetSize(&mut w, &mut h)
            .map_err(|e| format!("WIC GetSize error: {e}"))?;

        if w == 0 || h == 0 {
            return Err("WIC decoded empty image".to_string());
        }
        let original_width = w;
        let original_height = h;

        if let Some(limit) = max_side
            && (w > limit || h > limit)
        {
            let scale = (limit as f64 / w.max(h) as f64).min(1.0);
            let nw = ((w as f64 * scale).round() as u32).max(1);
            let nh = ((h as f64 * scale).round() as u32).max(1);
            let scaler = factory
                .CreateBitmapScaler()
                .map_err(|e| format!("WIC scaler error: {e}"))?;
            scaler
                .Initialize(&source, nw, nh, interp_mode)
                .map_err(|e| format!("WIC scaler init error: {e}"))?;
            source = scaler
                .cast()
                .map_err(|e| format!("WIC scaler cast error: {e}"))?;
            w = nw;
            h = nh;
        }

        let converter = factory
            .CreateFormatConverter()
            .map_err(|e| format!("WIC converter error: {e}"))?;
        converter
            .Initialize(
                &source,
                pixel_format,
                WICBitmapDitherTypeNone,
                None,
                0.0,
                WICBitmapPaletteTypeMedianCut,
            )
            .map_err(|e| format!("WIC converter init error: {e}"))?;

        let stride = w
            .checked_mul(4)
            .ok_or_else(|| "Image stride overflow".to_string())?;
        let buf_len = (stride as usize)
            .checked_mul(h as usize)
            .ok_or_else(|| "Image buffer overflow".to_string())?;
        let mut buf = vec![0u8; buf_len];

        let converted_src: IWICBitmapSource = converter
            .cast()
            .map_err(|e| format!("WIC converted cast error: {e}"))?;
        converted_src
            .CopyPixels(std::ptr::null(), stride, &mut buf)
            .map_err(|e| format!("WIC CopyPixels error: {e}"))?;

        Ok((w, h, original_width, original_height, buf))
    }
}
