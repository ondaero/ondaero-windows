// SPDX-License-Identifier: GPL-3.0-or-later

//! The pictures a note shows: fetched from the hub on a thread of their own, kept in memory as pixels while their
//! task is open, and nowhere on the disk.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};

use windows::Win32::Graphics::Direct2D::{ID2D1Bitmap1, ID2D1DeviceContext5};
use windows::core::{Interface, Result};

/// A picture's longest side as it is kept: enough for a whole 4K screen's height.
const MOST: u32 = 2400;
/// What is not read at all: a picture of more pixels than this.
const LARGEST: u64 = 200_000_000;

/// Its pixels (blue, green, red, alpha, multiplied by it).
pub struct Pixels {
    data: Vec<u8>,
    pub size: (u32, u32),
}

/// What came so far; none for one that could not be read.
static CAME: Mutex<Option<HashMap<String, Option<Arc<Pixels>>>>> = Mutex::new(None);

/// What a file's kind says it can be shown as.
pub fn shown(mime: &str) -> bool {
    matches!(
        mime,
        "image/png" | "image/jpeg" | "image/gif" | "image/webp" | "image/bmp" | "image/avif"
    )
}

/// The picture `id` came as `bytes`, or could not be fetched. Called on the thread that fetched it.
pub fn came(id: &str, bytes: Option<&[u8]>) {
    let pixels = bytes.and_then(|bytes| read(bytes).ok()).map(Arc::new);
    if let Ok(mut all) = CAME.lock() {
        all.get_or_insert_default().insert(id.to_owned(), pixels);
    }
}

pub enum Picture {
    /// On its way.
    Waiting,
    /// Could not be fetched or read.
    Failed,
    Ready(ID2D1Bitmap1, (u32, u32)),
}

/// Those on show: as the graphics device keeps them, and the ones asked for.
#[derive(Default)]
pub struct Pictures {
    bitmaps: RefCell<HashMap<String, (usize, ID2D1Bitmap1)>>,
    asked: RefCell<HashSet<String>>,
    wanted: RefCell<Vec<(String, String)>>,
}

impl Pictures {
    /// The picture `id` (its file is called `name`), asked for the first time it is shown.
    pub fn get(&self, context: &ID2D1DeviceContext5, id: &str, name: &str) -> Picture {
        let pixels = CAME
            .lock()
            .ok()
            .and_then(|all| all.as_ref().and_then(|all| all.get(id).cloned()));
        let pixels = match pixels {
            Some(Some(pixels)) => pixels,
            Some(None) => return Picture::Failed,
            None => {
                if self.asked.borrow_mut().insert(id.to_owned()) {
                    self.wanted
                        .borrow_mut()
                        .push((id.to_owned(), name.to_owned()));
                }
                return Picture::Waiting;
            }
        };
        let device = unsafe { context.GetDevice() }.map_or(0, |device| device.as_raw() as usize);
        if let Some((of, bitmap)) = self.bitmaps.borrow().get(id)
            && *of == device
        {
            return Picture::Ready(bitmap.clone(), pixels.size);
        }
        match bitmap(context, &pixels) {
            Ok(bitmap) => {
                let kept = (device, bitmap.clone());
                self.bitmaps.borrow_mut().insert(id.to_owned(), kept);
                Picture::Ready(bitmap, pixels.size)
            }
            Err(_) => Picture::Failed,
        }
    }

    /// Those to fetch now, by id and name.
    pub fn take_wanted(&self) -> Vec<(String, String)> {
        std::mem::take(&mut *self.wanted.borrow_mut())
    }

    /// Another task is open, or none: its pictures go.
    pub fn clear(&self) {
        self.bitmaps.borrow_mut().clear();
        self.asked.borrow_mut().clear();
        self.wanted.borrow_mut().clear();
        if let Ok(mut all) = CAME.lock() {
            *all = None;
        }
    }

    /// The hub is back: those that could not be fetched are asked for again.
    pub fn again(&self) {
        if let Ok(mut all) = CAME.lock()
            && let Some(all) = all.as_mut()
        {
            let mut asked = self.asked.borrow_mut();
            all.retain(|id, pixels| {
                if pixels.is_none() {
                    asked.remove(id);
                }
                pixels.is_some()
            });
        }
    }
}

fn bitmap(context: &ID2D1DeviceContext5, pixels: &Pixels) -> Result<ID2D1Bitmap1> {
    use windows::Win32::Graphics::Direct2D::Common::{
        D2D_SIZE_U, D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_PIXEL_FORMAT,
    };
    use windows::Win32::Graphics::Direct2D::D2D1_BITMAP_PROPERTIES1;
    use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
    let (width, height) = pixels.size;
    unsafe {
        context.CreateBitmap(
            D2D_SIZE_U { width, height },
            Some(pixels.data.as_ptr().cast()),
            width * 4,
            &D2D1_BITMAP_PROPERTIES1 {
                pixelFormat: D2D1_PIXEL_FORMAT {
                    format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                },
                dpiX: 96.0,
                dpiY: 96.0,
                ..Default::default()
            },
        )
    }
}

/// `bytes` read as Windows reads pictures, turned as the camera was held, and made smaller where it is larger than
/// any screen shows.
fn read(bytes: &[u8]) -> Result<Pixels> {
    use windows::Win32::Foundation::E_FAIL;
    use windows::Win32::Graphics::Imaging::{
        CLSID_WICImagingFactory, GUID_WICPixelFormat32bppPBGRA, IWICBitmapSource,
        IWICImagingFactory, WICBitmapDitherTypeNone, WICBitmapInterpolationModeFant,
        WICBitmapPaletteTypeMedianCut, WICBitmapTransformFlipHorizontal, WICBitmapTransformOptions,
        WICBitmapTransformRotate0, WICBitmapTransformRotate90, WICBitmapTransformRotate180,
        WICBitmapTransformRotate270, WICDecodeMetadataCacheOnDemand,
    };
    use windows::Win32::System::Com::{
        CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx,
    };
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let factory: IWICImagingFactory =
            CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
        let stream = factory.CreateStream()?;
        stream.InitializeFromMemory(bytes)?;
        let decoder = factory.CreateDecoderFromStream(
            &stream,
            std::ptr::null(),
            WICDecodeMetadataCacheOnDemand,
        )?;
        let frame = decoder.GetFrame(0)?;
        let (mut width, mut height) = (0, 0);
        frame.GetSize(&mut width, &mut height)?;
        if width == 0 || height == 0 || u64::from(width) * u64::from(height) > LARGEST {
            return Err(E_FAIL.into());
        }
        let held = frame
            .GetMetadataQueryReader()
            .ok()
            .and_then(|reader| {
                let mut value = Default::default();
                reader
                    .GetMetadataByName(windows::core::w!("/app1/ifd/{ushort=274}"), &mut value)
                    .ok()?;
                u16::try_from(&value).ok()
            })
            .unwrap_or(1);
        let mut source: IWICBitmapSource = frame.cast()?;
        let most = width.max(height);
        if most > MOST {
            let small =
                |side: u32| ((u64::from(side) * u64::from(MOST) / u64::from(most)) as u32).max(1);
            let scaler = factory.CreateBitmapScaler()?;
            (width, height) = (small(width), small(height));
            scaler.Initialize(&source, width, height, WICBitmapInterpolationModeFant)?;
            source = scaler.cast()?;
        }
        let converter = factory.CreateFormatConverter()?;
        converter.Initialize(
            &source,
            &GUID_WICPixelFormat32bppPBGRA,
            WICBitmapDitherTypeNone,
            None,
            0.0,
            WICBitmapPaletteTypeMedianCut,
        )?;
        source = converter.cast()?;
        let flip = WICBitmapTransformFlipHorizontal.0;
        let turn = match held {
            2 => WICBitmapTransformRotate0.0 | flip,
            3 => WICBitmapTransformRotate180.0,
            4 => WICBitmapTransformRotate180.0 | flip,
            5 => WICBitmapTransformRotate270.0 | flip,
            6 => WICBitmapTransformRotate90.0,
            7 => WICBitmapTransformRotate90.0 | flip,
            8 => WICBitmapTransformRotate270.0,
            _ => WICBitmapTransformRotate0.0,
        };
        if turn != WICBitmapTransformRotate0.0 {
            // Turned from memory: a decoder turned on the fly reads its lines over and over.
            let whole = factory.CreateBitmapFromSource(
                &source,
                windows::Win32::Graphics::Imaging::WICBitmapCacheOnLoad,
            )?;
            let turned = factory.CreateBitmapFlipRotator()?;
            turned.Initialize(&whole, WICBitmapTransformOptions(turn))?;
            turned.GetSize(&mut width, &mut height)?;
            source = turned.cast()?;
        }
        let mut data = vec![0u8; width as usize * height as usize * 4];
        source.CopyPixels(std::ptr::null(), width * 4, &mut data)?;
        Ok(Pixels {
            data,
            size: (width, height),
        })
    }
}

#[cfg(test)]
pub fn ready(id: &str) -> bool {
    let all = CAME.lock().unwrap();
    all.as_ref()
        .is_some_and(|all| matches!(all.get(id), Some(Some(_))))
}

/// A picture made for a test: a sky and a field, `size` pixels.
#[cfg(test)]
pub fn paint(id: &str, size: (u32, u32)) {
    let (w, h) = size;
    let mut data = Vec::with_capacity((w * h * 4) as usize);
    for y in 0..h {
        for x in 0..w {
            let hill = h * 3 / 5 + (x * 7 / w * 13) % (h / 9).max(1);
            let pixel = if y < hill {
                [230 - (y * 60 / h) as u8, 170, 90 + (y * 90 / h) as u8, 255]
            } else {
                [70, 140 - (y * 40 / h) as u8, 60, 255]
            };
            data.extend(pixel);
        }
    }
    if let Ok(mut all) = CAME.lock() {
        all.get_or_insert_default()
            .insert(id.to_owned(), Some(Arc::new(Pixels { data, size })));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_photo_is_turned_as_the_camera_was_held() {
        // Red at the left and blue at the right, held so that its left is up.
        let photo = read(include_bytes!("testdata/turned.jpg")).unwrap();
        assert_eq!(photo.size, (16, 32));
        let at = |x: usize, y: usize| &photo.data[(y * 16 + x) * 4..][..3];
        let (up, down) = (at(8, 4), at(8, 28));
        assert!(up[2] > 200 && up[0] < 60, "red above: {up:?}");
        assert!(down[0] > 200 && down[2] < 60, "blue below: {down:?}");
        assert!(read(b"not a picture").is_err());
    }
}
