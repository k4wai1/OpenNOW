use std::sync::atomic::{AtomicU64, Ordering};

use crate::{ColorMatrix, ColorRange, DecodedVideoFrame, Error, FramePlane, PixelFormat};

static SEQUENCE: AtomicU64 = AtomicU64::new(1);

#[derive(Debug, Clone, Copy)]
pub struct CpuPlanesView<'a> {
    pub width: u32,
    pub height: u32,
    pub format: PixelFormat,
    pub color_range: ColorRange,
    pub color_matrix: ColorMatrix,
    pub planes: &'a [FramePlane],
}

#[derive(Debug)]
pub struct LinuxOpenGLFrame {
    frame: DecodedVideoFrame,
    sequence: u64,
}

impl LinuxOpenGLFrame {
    pub fn new(frame: DecodedVideoFrame) -> crate::Result<Self> {
        frame.validate()?;
        if frame.format.color_transfer != crate::ColorTransfer::Sdr {
            return Err(Error::InvalidFormat(
                "OpenGL presentation requires 8-bit 4:2:0 SDR frames".to_owned(),
            ));
        }
        if !matches!(frame.format.pixel_format, PixelFormat::Nv12 | PixelFormat::I420) {
            return Err(Error::InvalidFormat(
                "OpenGL presentation requires NV12 or YUV420P planes".to_owned(),
            ));
        }
        if frame.dmabuf.is_some() || frame.vulkan.is_some() {
            return Err(Error::InvalidFormat(
                "OpenGL planar presentation requires CPU-downloaded NV12 frames, not GPU-only surfaces".to_owned(),
            ));
        }
        if frame.planes.len() != 2 && frame.planes.len() != 3 {
            return Err(Error::InvalidFormat(
                "OpenGL presentation requires two or three 4:2:0 planes".to_owned(),
            ));
        }
        Ok(Self {
            frame,
            sequence: SEQUENCE.fetch_add(1, Ordering::Relaxed),
        })
    }

    pub fn planes_view(&self) -> CpuPlanesView<'_> {
        CpuPlanesView {
            width: self.frame.format.width,
            height: self.frame.format.height,
            format: self.frame.format.pixel_format,
            color_range: self.frame.format.color_range,
            color_matrix: self.frame.format.color_matrix,
            planes: &self.frame.planes,
        }
    }

    pub fn width(&self) -> u32 {
        self.frame.format.width
    }

    pub fn height(&self) -> u32 {
        self.frame.format.height
    }

    pub fn sequence(&self) -> u64 {
        self.sequence
    }

    pub fn presentation_time_ns(&self) -> u64 {
        self.frame.timestamp_us.saturating_mul(1_000)
    }
}
