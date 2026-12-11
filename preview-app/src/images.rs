//! Image decoding through WIC, which ships with Windows and costs nothing in
//! the download. Per-format decoders can be added later for machines that lack
//! a codec (HEIC needs the HEIF Image Extensions from the Store).

use std::path::Path;

use windows::core::Interface;
use windows::Win32::Foundation::GENERIC_READ;
use windows::Win32::Graphics::Imaging::{
    CLSID_WICImagingFactory, GUID_WICPixelFormat32bppBGRA, IWICBitmapScaler, IWICBitmapSource,
    IWICFormatConverter, IWICImagingFactory, WICBitmapDitherTypeNone, WICBitmapInterpolationModeFant,
    WICBitmapPaletteTypeCustom, WICDecodeMetadataCacheOnDemand,
};
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};
use windows::core::HSTRING;

/// Decode `path` scaled to `target_w` wide, returning RGBA bytes.
pub fn decode(path: &Path, target_w: u32) -> Option<(u32, u32, Vec<u8>)> {
    unsafe { decode_inner(path, target_w) }
}

unsafe fn decode_inner(path: &Path, target_w: u32) -> Option<(u32, u32, Vec<u8>)> {
    let factory: IWICImagingFactory =
        CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).ok()?;
    let name = HSTRING::from(path.as_os_str());
    let decoder = factory
        .CreateDecoderFromFilename(&name, None, GENERIC_READ, WICDecodeMetadataCacheOnDemand)
        .ok()?;
    let frame = decoder.GetFrame(0).ok()?;

    let mut w = 0u32;
    let mut h = 0u32;
    frame.GetSize(&mut w, &mut h).ok()?;
    if w == 0 || h == 0 {
        return None;
    }

    let scale = (target_w as f32 / w as f32).min(1.0);
    let tw = ((w as f32 * scale).round() as u32).max(1);
    let th = ((h as f32 * scale).round() as u32).max(1);

    let source: IWICBitmapSource = frame.cast().ok()?;
    let scaler: IWICBitmapScaler = factory.CreateBitmapScaler().ok()?;
    scaler
        .Initialize(&source, tw, th, WICBitmapInterpolationModeFant)
        .ok()?;
    let scaled: IWICBitmapSource = scaler.cast().ok()?;

    let converter: IWICFormatConverter = factory.CreateFormatConverter().ok()?;
    let palette = factory.CreatePalette().ok()?;
    converter
        .Initialize(
            &scaled,
            &GUID_WICPixelFormat32bppBGRA,
            WICBitmapDitherTypeNone,
            &palette,
            0.0,
            WICBitmapPaletteTypeCustom,
        )
        .ok()?;
    let converted: IWICBitmapSource = converter.cast().ok()?;

    let stride = tw * 4;
    let mut buf = vec![0u8; (stride * th) as usize];
    converted.CopyPixels(std::ptr::null(), stride, &mut buf).ok()?;

    // WIC gives BGRA; Slint wants RGBA.
    for px in buf.chunks_exact_mut(4) {
        px.swap(0, 2);
    }
    Some((tw, th, buf))
}

/// Natural pixel size without decoding the whole image.
pub fn dimensions(path: &Path) -> Option<(u32, u32)> {
    unsafe {
        let factory: IWICImagingFactory =
            CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).ok()?;
        let name = HSTRING::from(path.as_os_str());
        let decoder = factory
            .CreateDecoderFromFilename(&name, None, GENERIC_READ, WICDecodeMetadataCacheOnDemand)
            .ok()?;
        let frame = decoder.GetFrame(0).ok()?;
        let mut w = 0u32;
        let mut h = 0u32;
        frame.GetSize(&mut w, &mut h).ok()?;
        Some((w, h))
    }
}
