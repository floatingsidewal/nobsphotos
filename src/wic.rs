//! Windows Imaging Component fallback: HEIC, AVIF, camera RAW, JPEG XR and
//! anything else a Windows codec is installed for.

use anyhow::{anyhow, Result};
use image::RgbaImage;
use std::path::Path;
use windows::core::HSTRING;
use windows::Win32::Foundation::GENERIC_READ;
use windows::Win32::Graphics::Imaging::*;
use windows::Win32::System::Com::*;

pub fn decode(path: &Path) -> Result<RgbaImage> {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let factory: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
        let wpath = HSTRING::from(path.as_os_str());
        let decoder = factory
            .CreateDecoderFromFilename(&wpath, None, GENERIC_READ, WICDecodeMetadataCacheOnDemand)
            .map_err(|e| anyhow!("no Windows codec for this file ({e})"))?;
        let frame = decoder.GetFrame(0)?;
        let source: IWICBitmapSource = frame.into();
        let conv = WICConvertBitmapSource(&GUID_WICPixelFormat32bppRGBA, &source)?;
        let (mut w, mut h) = (0u32, 0u32);
        conv.GetSize(&mut w, &mut h)?;
        let mut buf = vec![0u8; w as usize * h as usize * 4];
        conv.CopyPixels(std::ptr::null(), w * 4, &mut buf)?;
        RgbaImage::from_raw(w, h, buf).ok_or_else(|| anyhow!("bad image size"))
    }
}
