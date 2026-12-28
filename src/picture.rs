//! Pictures, read and written by Windows itself. It can read an iPhone's HEIC photos if its HEIF and
//! HEVC extensions are there, which most laptops have.

use std::path::Path;
use std::time::{Duration, Instant};

use windows::Foundation::{AsyncStatus, IAsyncAction, IAsyncOperation};
use windows::Graphics::Imaging::*;
use windows::Storage::{FileAccessMode, StorageFile};
use windows::Win32::Foundation::E_ABORT;
use windows::Win32::System::LibraryLoader::{LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW};
use windows::core::{Error, GUID, HSTRING, PCWSTR, Result, RuntimeType, w};

const PATIENCE: Duration = Duration::from_secs(60);

/// The kind of picture, from its first bytes. Names can be wrong.
pub fn kind(data: &[u8]) -> Option<&'static str> {
    match data {
        [0xff, 0xd8, 0xff, ..] => Some("jpg"),
        [0x89, b'P', b'N', b'G', b'\r', b'\n', 0x1a, b'\n', ..] => Some("png"),
        [b'G', b'I', b'F', b'8', b'7' | b'9', b'a', ..] => Some("gif"),
        [b'R', b'I', b'F', b'F', _, _, _, _, b'W', b'E', b'B', b'P', ..] => Some("webp"),
        [_, _, _, _, b'f', b't', b'y', b'p', brand @ ..]
            if [b"heic", b"heix", b"heim", b"heis", b"mif1", b"msf1"].iter().any(|known| brand.starts_with(*known)) =>
        {
            Some("heic")
        }
        _ => None,
    }
}

/// The type of a picture that browsers can show, going by its name.
pub fn shown_as(path: &Path) -> Option<&'static str> {
    match path.extension()?.to_str()?.to_ascii_lowercase().as_str() {
        "jpg" | "jpeg" => Some("image/jpeg"),
        "png" => Some("image/png"),
        "gif" => Some("image/gif"),
        "webp" => Some("image/webp"),
        _ => None,
    }
}

pub fn is_shown(path: &Path) -> bool {
    shown_as(path).is_some()
}

fn wait(status: impl Fn() -> Result<AsyncStatus>) -> Result<()> {
    let end = Instant::now() + PATIENCE;
    while status()? == AsyncStatus::Started {
        if Instant::now() > end {
            return Err(Error::new(E_ABORT, "it took too long"));
        }
        std::thread::sleep(Duration::from_millis(3));
    }
    Ok(())
}

fn finish<T: RuntimeType + 'static>(operation: IAsyncOperation<T>) -> Result<T> {
    wait(|| operation.Status())?;
    operation.GetResults()
}

fn finish_action(action: IAsyncAction) -> Result<()> {
    wait(|| action.Status())?;
    action.GetResults()
}

fn file(path: &Path) -> Result<StorageFile> {
    let path = std::path::absolute(path).unwrap_or_else(|_| path.into());
    finish(StorageFile::GetFileFromPathAsync(&HSTRING::from(path.as_os_str()))?)
}

/// Microsoft's decoders for HEIC and the like look for these next to this program first, whatever
/// host::trust_only_windows says. If Windows' own are there already, they take those.
const DECODERS_NEED: [PCWSTR; 5] = [w!("d2d1.dll"), w!("d3d11.dll"), w!("dxgi.dll"), w!("mfplat.dll"), w!("mscms.dll")];

fn decoder(path: &Path) -> Result<BitmapDecoder> {
    for library in DECODERS_NEED {
        let _ = unsafe { LoadLibraryExW(library, None, LOAD_LIBRARY_SEARCH_SYSTEM32) };
    }
    finish(BitmapDecoder::CreateAsync(&finish(file(path)?.OpenAsync(FileAccessMode::Read)?)?)?)
}

/// An iPhone photo as a JPG that opens anywhere: upright, and in standard instead of wide colour.
pub fn heic_to_jpg(from: &Path, to: &Path) -> Result<()> {
    convert(from, to, BitmapEncoder::JpegEncoderId()?)
}

pub fn bmp_to_png(from: &Path, to: &Path) -> Result<()> {
    convert(from, to, BitmapEncoder::PngEncoderId()?)
}

fn convert(from: &Path, to: &Path, kind: GUID) -> Result<()> {
    let bitmap = finish(decoder(from)?.GetSoftwareBitmapTransformedAsync(
        BitmapPixelFormat::Bgra8,
        BitmapAlphaMode::Ignore,
        &BitmapTransform::new()?,
        ExifOrientationMode::RespectExifOrientation,
        ColorManagementMode::ColorManageToSRgb,
    )?)?;
    std::fs::write(to, "").map_err(Error::from)?;
    let stream = finish(file(to)?.OpenAsync(FileAccessMode::ReadWrite)?)?;
    let encoder = finish(BitmapEncoder::CreateAsync(kind, &stream)?)?;
    encoder.SetSoftwareBitmap(&bitmap)?;
    finish_action(encoder.FlushAsync()?)?;
    stream.Close()
}

/// The picture as the clipboard wants it: 24 bits a pixel, bottom row first, on white.
pub fn as_dib(path: &Path) -> Result<Vec<u8>> {
    let decoder = decoder(path)?;
    let (width, height) = (decoder.OrientedPixelWidth()? as usize, decoder.OrientedPixelHeight()? as usize);
    let pixels = finish(decoder.GetPixelDataTransformedAsync(
        BitmapPixelFormat::Bgra8,
        BitmapAlphaMode::Straight,
        &BitmapTransform::new()?,
        ExifOrientationMode::RespectExifOrientation,
        ColorManagementMode::ColorManageToSRgb,
    )?)?
    .DetachPixelData()?;
    let row = (width * 3).next_multiple_of(4);
    let mut dib = Vec::with_capacity(40 + row * height);
    dib.extend(40u32.to_le_bytes());
    dib.extend((width as i32).to_le_bytes());
    dib.extend((height as i32).to_le_bytes());
    dib.extend(1u16.to_le_bytes());
    dib.extend(24u16.to_le_bytes());
    dib.extend(0u32.to_le_bytes()); // not compressed
    dib.extend(((row * height) as u32).to_le_bytes());
    dib.extend([0; 16]);
    for line in pixels.chunks_exact(width * 4).rev() {
        let start = dib.len();
        for pixel in line.chunks_exact(4) {
            let alpha = pixel[3] as u32;
            dib.extend(pixel[..3].iter().map(|&color| ((color as u32 * alpha + 255 * (255 - alpha) + 127) / 255) as u8));
        }
        dib.resize(start + row, 0);
    }
    Ok(dib)
}
