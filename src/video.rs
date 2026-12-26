use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use windows::Graphics::Capture::{
    Direct3D11CaptureFrame, Direct3D11CaptureFramePool, GraphicsCaptureItem, GraphicsCaptureSession,
};
use windows::Graphics::DirectX::Direct3D11::IDirect3DDevice;
use windows::Graphics::DirectX::DirectXPixelFormat;
use windows::Win32::Foundation::{E_FAIL, HMODULE};
use windows::Win32::Graphics::Direct3D::{D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_UNKNOWN};
use windows::Win32::Graphics::Direct3D11::{
    D3D11_BIND_RENDER_TARGET, D3D11_BIND_SHADER_RESOURCE, D3D11_BOX,
    D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_CREATE_DEVICE_VIDEO_SUPPORT, D3D11_SDK_VERSION,
    D3D11CreateDevice, ID3D11Device, ID3D11DeviceContext, ID3D11Multithread, ID3D11Texture2D,
};
use windows::Win32::Graphics::Dwm::DwmFlush;
use windows::Win32::Graphics::Dxgi::{
    CreateDXGIFactory1, IDXGIAdapter, IDXGIDevice, IDXGIFactory1,
};
use windows::Win32::Graphics::Gdi::HMONITOR;
use windows::Win32::Media::MediaFoundation::{
    IMFAttributes, IMFDXGIBuffer, IMFDXGIDeviceManager, IMFMediaType, IMFSample, IMFSinkWriter,
    IMFVideoSampleAllocatorEx, MF_E_SAMPLEALLOCATOR_EMPTY, MF_MT_AVG_BITRATE, MF_MT_FRAME_RATE,
    MF_MT_FRAME_SIZE, MF_MT_INTERLACE_MODE, MF_MT_MAJOR_TYPE, MF_MT_PIXEL_ASPECT_RATIO,
    MF_MT_SUBTYPE, MF_MT_TRANSFER_FUNCTION, MF_MT_VIDEO_NOMINAL_RANGE, MF_MT_VIDEO_PRIMARIES,
    MF_MT_YUV_MATRIX, MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS, MF_SA_D3D11_BINDFLAGS,
    MF_SINK_WRITER_D3D_MANAGER, MF_VERSION, MFCreateAttributes, MFCreateDXGIDeviceManager,
    MFCreateMediaType, MFCreateSinkWriterFromURL, MFCreateVideoSampleAllocatorEx,
    MFMediaType_Video, MFNominalRange_16_235, MFSTARTUP_LITE, MFShutdown, MFStartup,
    MFVideoFormat_ARGB32, MFVideoFormat_H264, MFVideoFormat_HEVC, MFVideoInterlace_Progressive,
    MFVideoPrimaries_BT709, MFVideoTransFunc_709, MFVideoTransferMatrix_BT709,
};
use windows::Win32::System::Com::CoIncrementMTAUsage;
use windows::Win32::System::LibraryLoader::LoadLibraryW;
use windows::Win32::System::WinRT::Direct3D11::{
    CreateDirect3D11DeviceFromDXGIDevice, IDirect3DDxgiInterfaceAccess,
};
use windows::Win32::System::WinRT::Graphics::Capture::IGraphicsCaptureItemInterop;
use windows::core::{Error, HSTRING, IInspectable, Interface, Result, factory, w};

use crate::geometry::Rect;

const FRAMES_PER_SECOND: u32 = 60;
const FRAME_TICKS: i64 = 10_000_000 / FRAMES_PER_SECOND as i64;
const FIRST_FRAME_TIMEOUT: Duration = Duration::from_secs(10);
const CAPTURE_BUFFERS: i32 = 3;
const MAX_QUEUED_FRAMES: u32 = 8;
const H264_MAX_SIDE: i32 = 4096;
const MAX_CPU_ENCODED_PIXELS: i32 = 2560 * 1440;
const MIN_BITRATE: u64 = 4_000_000;
const MAX_BITRATE: u64 = 80_000_000;

pub struct Recorder {
    monitor: HMONITOR,
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    runtime: Runtime,
}

impl Recorder {
    pub fn prepare(monitor: HMONITOR) -> Result<Self> {
        let runtime = Runtime::start()?;
        let (device, context) = create_device(monitor)?;
        Ok(Self {
            monitor,
            device,
            context,
            runtime,
        })
    }

    pub fn record(
        self,
        monitor: HMONITOR,
        crop: Rect,
        path: &Path,
        stop: &AtomicBool,
        on_started: impl FnOnce(),
    ) -> Result<bool> {
        let Self {
            monitor: prepared_for,
            mut device,
            mut context,
            runtime: _runtime,
        } = self;
        if monitor != prepared_for {
            (device, context) = create_device(monitor)?;
        }
        let encoder = Encoder::new(&device, crop, path)?;
        let _ = unsafe { DwmFlush() };
        let capture = Capture::start(&device, monitor)?;
        let mut frame = capture.first_frame()?;
        if stop.load(Ordering::Relaxed) {
            return Ok(false);
        }
        on_started();

        let started = Instant::now();
        let mut index = 0;
        loop {
            let stopping = stop.load(Ordering::Relaxed);
            while let Ok(newer) = capture.frames.TryGetNextFrame() {
                let _ = frame.Close();
                frame = newer;
            }
            encoder.write(&context, &frame, index)?;
            if stopping {
                break;
            }
            let elapsed = started.elapsed();
            index = (index + 1).max(elapsed.as_micros() as i64 * 10 / FRAME_TICKS);
            let due = Duration::from_micros((index * FRAME_TICKS / 10) as u64);
            thread::sleep(due.saturating_sub(elapsed));
        }
        unsafe { encoder.writer.Finalize()? };
        Ok(true)
    }
}

struct Runtime;

impl Runtime {
    fn start() -> Result<Self> {
        unsafe {
            LoadLibraryW(w!("mfreadwrite.dll"))?;
            for encoder_part in [w!("mfh264enc.dll"), w!("msvproc.dll")] {
                let _ = LoadLibraryW(encoder_part);
            }
            CoIncrementMTAUsage()?;
            MFStartup(MF_VERSION, MFSTARTUP_LITE)?;
        }
        Ok(Self)
    }
}

impl Drop for Runtime {
    fn drop(&mut self) {
        let _ = unsafe { MFShutdown() };
    }
}

struct Capture {
    frames: Direct3D11CaptureFramePool,
    session: GraphicsCaptureSession,
}

impl Capture {
    fn start(device: &ID3D11Device, monitor: HMONITOR) -> Result<Self> {
        let dxgi: IDXGIDevice = device.cast()?;
        let direct3d: IInspectable = unsafe { CreateDirect3D11DeviceFromDXGIDevice(&dxgi)? };
        let direct3d: IDirect3DDevice = direct3d.cast()?;
        let interop = factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>()?;
        let item: GraphicsCaptureItem = unsafe { interop.CreateForMonitor(monitor)? };
        let frames = Direct3D11CaptureFramePool::CreateFreeThreaded(
            &direct3d,
            DirectXPixelFormat::B8G8R8A8UIntNormalized,
            CAPTURE_BUFFERS,
            item.Size()?,
        )?;
        let session = frames.CreateCaptureSession(&item)?;
        let _ = session.SetIsBorderRequired(false);
        let capture = Self { frames, session };
        capture.session.StartCapture()?;
        Ok(capture)
    }

    fn first_frame(&self) -> Result<Direct3D11CaptureFrame> {
        let started = Instant::now();
        loop {
            match self.frames.TryGetNextFrame() {
                Ok(frame) => return Ok(frame),
                Err(_) if started.elapsed() < FIRST_FRAME_TIMEOUT => {
                    thread::sleep(Duration::from_millis(2));
                }
                Err(_) => return Err(Error::new(E_FAIL, "The screen could not be recorded")),
            }
        }
    }
}

impl Drop for Capture {
    fn drop(&mut self) {
        let _ = self.session.Close();
        let _ = self.frames.Close();
    }
}

struct Encoder {
    writer: IMFSinkWriter,
    stream: u32,
    samples: IMFVideoSampleAllocatorEx,
    crop: D3D11_BOX,
}

impl Encoder {
    fn new(device: &ID3D11Device, crop: Rect, path: &Path) -> Result<Self> {
        let (width, height) = (crop.width(), crop.height());
        unsafe {
            let manager = device_manager(device)?;
            let options = attributes()?;
            let on_gpu = needs_gpu_encoder(width, height);
            options.SetUINT32(&MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS, on_gpu.into())?;
            options.SetUnknown(&MF_SINK_WRITER_D3D_MANAGER, &manager)?;
            let writer = MFCreateSinkWriterFromURL(&HSTRING::from(path), None, &options)?;

            let encoded = video_type(width, height)?;
            let codec = if width.max(height) > H264_MAX_SIDE {
                MFVideoFormat_HEVC
            } else {
                MFVideoFormat_H264
            };
            encoded.SetGUID(&MF_MT_SUBTYPE, &raw const codec)?;
            encoded.SetUINT32(&MF_MT_AVG_BITRATE, bitrate(width, height))?;
            encoded.SetUINT32(&MF_MT_YUV_MATRIX, MFVideoTransferMatrix_BT709.0 as u32)?;
            encoded.SetUINT32(&MF_MT_VIDEO_PRIMARIES, MFVideoPrimaries_BT709.0 as u32)?;
            encoded.SetUINT32(&MF_MT_TRANSFER_FUNCTION, MFVideoTransFunc_709.0 as u32)?;
            encoded.SetUINT32(&MF_MT_VIDEO_NOMINAL_RANGE, MFNominalRange_16_235.0 as u32)?;
            let stream = writer.AddStream(&encoded)?;

            let captured = video_type(width, height)?;
            captured.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_ARGB32)?;
            writer.SetInputMediaType(stream, &captured, None)?;
            let samples = sample_allocator(&manager, &captured)?;
            writer.BeginWriting()?;

            Ok(Self {
                writer,
                stream,
                samples,
                crop: D3D11_BOX {
                    left: crop.left as u32,
                    top: crop.top as u32,
                    front: 0,
                    right: crop.right as u32,
                    bottom: crop.bottom as u32,
                    back: 1,
                },
            })
        }
    }

    fn write(
        &self,
        context: &ID3D11DeviceContext,
        frame: &Direct3D11CaptureFrame,
        index: i64,
    ) -> Result<()> {
        let sample = match unsafe { self.samples.AllocateSample() } {
            Err(error) if error.code() == MF_E_SAMPLEALLOCATOR_EMPTY => return Ok(()),
            sample => sample?,
        };
        unsafe {
            let access: IDirect3DDxgiInterfaceAccess = frame.Surface()?.cast()?;
            let source: ID3D11Texture2D = access.GetInterface()?;
            let (target, slice) = texture_of(&sample)?;
            context.CopySubresourceRegion(
                &target,
                slice,
                0,
                0,
                0,
                &source,
                0,
                Some(&raw const self.crop),
            );
            sample.SetSampleTime(index * FRAME_TICKS)?;
            sample.SetSampleDuration(FRAME_TICKS)?;
            self.writer.WriteSample(self.stream, &sample)
        }
    }
}

fn texture_of(sample: &IMFSample) -> Result<(ID3D11Texture2D, u32)> {
    unsafe {
        let buffer = sample.GetBufferByIndex(0)?;
        let dxgi: IMFDXGIBuffer = buffer.cast()?;
        let mut texture: Option<ID3D11Texture2D> = None;
        dxgi.GetResource(&ID3D11Texture2D::IID, (&raw mut texture).cast())?;
        buffer.SetCurrentLength(buffer.GetMaxLength()?)?;
        let texture = texture.ok_or_else(|| Error::from(E_FAIL))?;
        Ok((texture, dxgi.GetSubresourceIndex()?))
    }
}

fn create_device(monitor: HMONITOR) -> Result<(ID3D11Device, ID3D11DeviceContext)> {
    let adapter = adapter_of(monitor)?;
    let kind = if adapter.is_some() {
        D3D_DRIVER_TYPE_UNKNOWN
    } else {
        D3D_DRIVER_TYPE_HARDWARE
    };
    let (mut device, mut context) = (None, None);
    unsafe {
        D3D11CreateDevice(
            adapter.as_ref(),
            kind,
            HMODULE::default(),
            D3D11_CREATE_DEVICE_BGRA_SUPPORT | D3D11_CREATE_DEVICE_VIDEO_SUPPORT,
            None,
            D3D11_SDK_VERSION,
            Some(&raw mut device),
            None,
            Some(&raw mut context),
        )?;
    }
    let (Some(device), Some(context)) = (device, context) else {
        return Err(E_FAIL.into());
    };
    let shared: ID3D11Multithread = context.cast()?;
    let _ = unsafe { shared.SetMultithreadProtected(true) };
    Ok((device, context))
}

fn adapter_of(monitor: HMONITOR) -> Result<Option<IDXGIAdapter>> {
    unsafe {
        let factory: IDXGIFactory1 = CreateDXGIFactory1()?;
        let adapters = (0..).map_while(|index| factory.EnumAdapters(index).ok());
        for adapter in adapters {
            let mut outputs = (0..).map_while(|index| adapter.EnumOutputs(index).ok());
            if outputs.any(|output| output.GetDesc().is_ok_and(|desc| desc.Monitor == monitor)) {
                return Ok(Some(adapter));
            }
        }
    }
    Ok(None)
}

fn device_manager(device: &ID3D11Device) -> Result<IMFDXGIDeviceManager> {
    let (mut token, mut manager) = (0, None);
    unsafe {
        MFCreateDXGIDeviceManager(&raw mut token, &raw mut manager)?;
        let manager = manager.ok_or_else(|| Error::from(E_FAIL))?;
        manager.ResetDevice(device, token)?;
        Ok(manager)
    }
}

fn sample_allocator(
    manager: &IMFDXGIDeviceManager,
    format: &IMFMediaType,
) -> Result<IMFVideoSampleAllocatorEx> {
    unsafe {
        let mut allocator: Option<IMFVideoSampleAllocatorEx> = None;
        MFCreateVideoSampleAllocatorEx(
            &IMFVideoSampleAllocatorEx::IID,
            (&raw mut allocator).cast(),
        )?;
        let allocator = allocator.ok_or_else(|| Error::from(E_FAIL))?;
        allocator.SetDirectXManager(manager)?;
        let options = attributes()?;
        let bindings = D3D11_BIND_RENDER_TARGET.0 | D3D11_BIND_SHADER_RESOURCE.0;
        options.SetUINT32(&MF_SA_D3D11_BINDFLAGS, bindings as u32)?;
        allocator.InitializeSampleAllocatorEx(2, MAX_QUEUED_FRAMES, &options, format)?;
        Ok(allocator)
    }
}

fn attributes() -> Result<IMFAttributes> {
    let mut attributes = None;
    unsafe { MFCreateAttributes(&raw mut attributes, 2)? };
    attributes.ok_or_else(|| E_FAIL.into())
}

fn video_type(width: i32, height: i32) -> Result<IMFMediaType> {
    unsafe {
        let format = MFCreateMediaType()?;
        format.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
        format.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)?;
        format.SetUINT64(&MF_MT_FRAME_SIZE, packed(width as u32, height as u32))?;
        format.SetUINT64(&MF_MT_FRAME_RATE, packed(FRAMES_PER_SECOND, 1))?;
        format.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, packed(1, 1))?;
        Ok(format)
    }
}

fn needs_gpu_encoder(width: i32, height: i32) -> bool {
    width.max(height) > H264_MAX_SIDE || width * height > MAX_CPU_ENCODED_PIXELS
}

fn packed(high: u32, low: u32) -> u64 {
    u64::from(high) << 32 | u64::from(low)
}

fn bitrate(width: i32, height: i32) -> u32 {
    let pixels = width as u64 * height as u64;
    (pixels * u64::from(FRAMES_PER_SECOND) / 10).clamp(MIN_BITRATE, MAX_BITRATE) as u32
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_large_areas_wait_for_the_gpu_encoder() {
        assert!(!needs_gpu_encoder(2560, 1440));
        assert!(needs_gpu_encoder(3840, 2160));
        assert!(needs_gpu_encoder(5000, 200));
    }

    #[test]
    fn bitrate_follows_the_area_within_limits() {
        assert_eq!(bitrate(160, 64), 4_000_000);
        assert_eq!(bitrate(1920, 1080), 12_441_600);
        assert_eq!(bitrate(7680, 4320), 80_000_000);
    }
}
