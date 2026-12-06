//! DXGI Desktop Duplication capture of one monitor. Scaling and rotation run on the GPU (D3D11 video processor)
//! when the driver offers it, otherwise on the CPU. Frames without scaling are handed out straight from the mapped
//! staging texture, without a copy.

use std::mem::ManuallyDrop;
use std::time::{Duration, Instant};

use ::windows::Win32::Foundation::{E_ACCESSDENIED, HMODULE, RECT};
use ::windows::Win32::Graphics::Direct3D::{D3D_DRIVER_TYPE_UNKNOWN, D3D_FEATURE_LEVEL_11_0};
use ::windows::Win32::Graphics::Direct3D11::*;
use ::windows::Win32::Graphics::Dxgi::Common::*;
use ::windows::Win32::Graphics::Dxgi::*;
use ::windows::core::{BOOL, Interface};

use super::scale::{self, Scaler};
use super::{display, win_err};
use crate::*;

fn hr_err(context: &str, e: ::windows::core::Error) -> MediaError {
    win_err(context, e)
}

/// Errors after which the duplication (or the device) has to be created again.
fn is_lost(code: ::windows::core::HRESULT) -> bool {
    [
        DXGI_ERROR_ACCESS_LOST,
        DXGI_ERROR_INVALID_CALL,
        DXGI_ERROR_DEVICE_REMOVED,
        DXGI_ERROR_DEVICE_RESET,
        DXGI_ERROR_SESSION_DISCONNECTED,
        E_ACCESSDENIED,
    ]
    .contains(&code)
}

/// Errors that go away by themselves: secure desktop (UAC, lock screen), mode switch, too many duplications.
fn is_transient(code: ::windows::core::HRESULT) -> bool {
    is_lost(code) || code == DXGI_ERROR_NOT_CURRENTLY_AVAILABLE || code == DXGI_ERROR_UNSUPPORTED
}

fn rotation_quarter_turns(r: DXGI_MODE_ROTATION) -> u8 {
    match r {
        DXGI_MODE_ROTATION_ROTATE90 => 1,
        DXGI_MODE_ROTATION_ROTATE180 => 2,
        DXGI_MODE_ROTATION_ROTATE270 => 3,
        _ => 0,
    }
}

/// Size after rotating a `w` x `h` desktop texture by `turns` quarter turns.
fn rotated(w: u32, h: u32, turns: u8) -> (u32, u32) {
    if turns % 2 == 1 { (h, w) } else { (w, h) }
}

/// Rotates a BGRA picture clockwise by `turns` quarter turns, which turns the duplicated (unrotated) desktop image
/// into what the user sees on a rotated monitor.
pub(super) fn rotate(
    src: &[u8],
    stride: usize,
    w: u32,
    h: u32,
    turns: u8,
    dst: &mut Vec<u8>,
) -> (u32, u32) {
    let (dw, dh) = rotated(w, h, turns);
    dst.resize(dw as usize * dh as usize * 4, 0);
    let (w, h) = (w as usize, h as usize);
    for y in 0..dh as usize {
        let row = &mut dst[y * dw as usize * 4..][..dw as usize * 4];
        for (x, px) in row.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            let (sx, sy) = match turns {
                1 => (y, h - 1 - x),
                2 => (w - 1 - x, h - 1 - y),
                3 => (w - 1 - y, x),
                _ => (x, y),
            };
            px.copy_from_slice(&src[sy * stride + sx * 4..][..4]);
        }
    }
    (dw, dh)
}

pub(super) struct Device {
    pub device: ID3D11Device,
    pub ctx: ID3D11DeviceContext,
    pub output: IDXGIOutput1,
    pub video: bool,
}

pub(super) fn open_device(gdi_name: &str) -> Result<Device> {
    unsafe {
        let factory: IDXGIFactory1 =
            CreateDXGIFactory1().map_err(|e| hr_err("CreateDXGIFactory1", e))?;
        let mut a = 0;
        while let Ok(adapter) = factory.EnumAdapters1(a) {
            a += 1;
            let mut o = 0;
            while let Ok(output) = adapter.EnumOutputs(o) {
                o += 1;
                let Ok(desc) = output.GetDesc() else { continue };
                if super::wide_to_string(&desc.DeviceName) != gdi_name {
                    continue;
                }
                let output: IDXGIOutput1 = output.cast().map_err(|e| hr_err("IDXGIOutput1", e))?;
                let create = |flags: D3D11_CREATE_DEVICE_FLAG| {
                    let mut device = None;
                    let mut ctx = None;
                    D3D11CreateDevice(
                        &adapter,
                        D3D_DRIVER_TYPE_UNKNOWN,
                        HMODULE::default(),
                        flags,
                        Some(&[
                            D3D_FEATURE_LEVEL_11_0,
                            ::windows::Win32::Graphics::Direct3D::D3D_FEATURE_LEVEL_10_1,
                        ]),
                        D3D11_SDK_VERSION,
                        Some(&mut device),
                        None,
                        Some(&mut ctx),
                    )
                    .map(|_| (device.unwrap(), ctx.unwrap()))
                };
                let base = D3D11_CREATE_DEVICE_BGRA_SUPPORT;
                let (device, ctx, video) = match create(base | D3D11_CREATE_DEVICE_VIDEO_SUPPORT) {
                    Ok((d, c)) => (d, c, true),
                    Err(_) => {
                        let (d, c) = create(base).map_err(|e| hr_err("D3D11CreateDevice", e))?;
                        (d, c, false)
                    }
                };
                return Ok(Device {
                    device,
                    ctx,
                    output,
                    video,
                });
            }
        }
    }
    Err(MediaError::Other(anyhow::anyhow!(
        "no DXGI output for {gdi_name}"
    )))
}

pub(super) fn texture(
    device: &ID3D11Device,
    w: u32,
    h: u32,
    format: DXGI_FORMAT,
    usage: D3D11_USAGE,
    bind: u32,
    cpu: u32,
) -> Result<ID3D11Texture2D> {
    let desc = D3D11_TEXTURE2D_DESC {
        Width: w,
        Height: h,
        MipLevels: 1,
        ArraySize: 1,
        Format: format,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Usage: usage,
        BindFlags: bind,
        CPUAccessFlags: cpu,
        MiscFlags: 0,
    };
    let mut tex = None;
    unsafe { device.CreateTexture2D(&desc, None, Some(&mut tex)) }
        .map_err(|e| hr_err("CreateTexture2D", e))?;
    tex.ok_or_else(|| MediaError::Other(anyhow::anyhow!("CreateTexture2D returned nothing")))
}

pub(super) fn staging(device: &ID3D11Device, w: u32, h: u32) -> Result<ID3D11Texture2D> {
    texture(
        device,
        w,
        h,
        DXGI_FORMAT_B8G8R8A8_UNORM,
        D3D11_USAGE_STAGING,
        0,
        D3D11_CPU_ACCESS_READ.0 as u32,
    )
}

/// GPU scaling / rotation / format conversion with the D3D11 video processor.
pub(super) struct VideoScaler {
    vctx: ID3D11VideoContext,
    vp: ID3D11VideoProcessor,
    input: ID3D11Texture2D,
    input_view: ID3D11VideoProcessorInputView,
    pub output: ID3D11Texture2D,
    output_view: ID3D11VideoProcessorOutputView,
}

impl VideoScaler {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        device: &ID3D11Device,
        ctx: &ID3D11DeviceContext,
        src_w: u32,
        src_h: u32,
        format: DXGI_FORMAT,
        out_w: u32,
        out_h: u32,
        turns: u8,
    ) -> Result<Self> {
        let e = |c: &'static str| move |e: ::windows::core::Error| hr_err(c, e);
        unsafe {
            let vdev: ID3D11VideoDevice = device.cast().map_err(e("ID3D11VideoDevice"))?;
            let vctx: ID3D11VideoContext = ctx.cast().map_err(e("ID3D11VideoContext"))?;
            let rate = DXGI_RATIONAL {
                Numerator: 60,
                Denominator: 1,
            };
            let content = D3D11_VIDEO_PROCESSOR_CONTENT_DESC {
                InputFrameFormat: D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE,
                InputFrameRate: rate,
                InputWidth: src_w,
                InputHeight: src_h,
                OutputFrameRate: rate,
                OutputWidth: out_w,
                OutputHeight: out_h,
                Usage: D3D11_VIDEO_USAGE_OPTIMAL_SPEED,
            };
            let en = vdev
                .CreateVideoProcessorEnumerator(&content)
                .map_err(e("CreateVideoProcessorEnumerator"))?;
            let fin = en
                .CheckVideoProcessorFormat(format)
                .map_err(e("CheckVideoProcessorFormat"))?;
            let fout = en
                .CheckVideoProcessorFormat(DXGI_FORMAT_B8G8R8A8_UNORM)
                .map_err(e("CheckVideoProcessorFormat"))?;
            if fin & D3D11_VIDEO_PROCESSOR_FORMAT_SUPPORT_INPUT.0 as u32 == 0
                || fout & D3D11_VIDEO_PROCESSOR_FORMAT_SUPPORT_OUTPUT.0 as u32 == 0
            {
                return Err(MediaError::Unsupported("video processor format"));
            }
            if turns != 0 {
                let mut caps = D3D11_VIDEO_PROCESSOR_CAPS::default();
                en.GetVideoProcessorCaps(&mut caps)
                    .map_err(e("GetVideoProcessorCaps"))?;
                if caps.FeatureCaps & D3D11_VIDEO_PROCESSOR_FEATURE_CAPS_ROTATION.0 as u32 == 0 {
                    return Err(MediaError::Unsupported("video processor rotation"));
                }
            }
            let vp = vdev
                .CreateVideoProcessor(&en, 0)
                .map_err(e("CreateVideoProcessor"))?;
            let bind = (D3D11_BIND_RENDER_TARGET.0 | D3D11_BIND_SHADER_RESOURCE.0) as u32;
            let input = texture(device, src_w, src_h, format, D3D11_USAGE_DEFAULT, bind, 0)?;
            let output = texture(
                device,
                out_w,
                out_h,
                DXGI_FORMAT_B8G8R8A8_UNORM,
                D3D11_USAGE_DEFAULT,
                bind,
                0,
            )?;
            let ivd = D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC {
                FourCC: 0,
                ViewDimension: D3D11_VPIV_DIMENSION_TEXTURE2D,
                Anonymous: D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC_0 {
                    Texture2D: D3D11_TEX2D_VPIV {
                        MipSlice: 0,
                        ArraySlice: 0,
                    },
                },
            };
            let mut input_view = None;
            vdev.CreateVideoProcessorInputView(&input, &en, &ivd, Some(&mut input_view))
                .map_err(e("CreateVideoProcessorInputView"))?;
            let ovd = D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC {
                ViewDimension: D3D11_VPOV_DIMENSION_TEXTURE2D,
                Anonymous: D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC_0 {
                    Texture2D: D3D11_TEX2D_VPOV { MipSlice: 0 },
                },
            };
            let mut output_view = None;
            vdev.CreateVideoProcessorOutputView(&output, &en, &ovd, Some(&mut output_view))
                .map_err(e("CreateVideoProcessorOutputView"))?;

            let src_rect = RECT {
                left: 0,
                top: 0,
                right: src_w as i32,
                bottom: src_h as i32,
            };
            let dst_rect = RECT {
                left: 0,
                top: 0,
                right: out_w as i32,
                bottom: out_h as i32,
            };
            vctx.VideoProcessorSetStreamFrameFormat(&vp, 0, D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE);
            vctx.VideoProcessorSetStreamSourceRect(&vp, 0, true, Some(&src_rect));
            vctx.VideoProcessorSetStreamDestRect(&vp, 0, true, Some(&dst_rect));
            vctx.VideoProcessorSetOutputTargetRect(&vp, true, Some(&dst_rect));
            let full_range_rgb = D3D11_VIDEO_PROCESSOR_COLOR_SPACE { _bitfield: 0 };
            vctx.VideoProcessorSetStreamColorSpace(&vp, 0, &full_range_rgb);
            vctx.VideoProcessorSetOutputColorSpace(&vp, &full_range_rgb);
            vctx.VideoProcessorSetStreamAutoProcessingMode(&vp, 0, false);
            if turns != 0 {
                let r = match turns {
                    1 => D3D11_VIDEO_PROCESSOR_ROTATION_90,
                    2 => D3D11_VIDEO_PROCESSOR_ROTATION_180,
                    _ => D3D11_VIDEO_PROCESSOR_ROTATION_270,
                };
                vctx.VideoProcessorSetStreamRotation(&vp, 0, true, r);
            }
            Ok(Self {
                vctx,
                vp,
                input,
                input_view: input_view.unwrap(),
                output,
                output_view: output_view.unwrap(),
            })
        }
    }

    pub fn run(&self, ctx: &ID3D11DeviceContext, frame: &ID3D11Texture2D) -> Result<()> {
        unsafe {
            ctx.CopyResource(&self.input, frame);
            let stream = D3D11_VIDEO_PROCESSOR_STREAM {
                Enable: BOOL(1),
                OutputIndex: 0,
                InputFrameOrField: 0,
                PastFrames: 0,
                FutureFrames: 0,
                ppPastSurfaces: std::ptr::null_mut(),
                pInputSurface: ManuallyDrop::new(Some(self.input_view.clone())),
                ppFutureSurfaces: std::ptr::null_mut(),
                ppPastSurfacesRight: std::ptr::null_mut(),
                pInputSurfaceRight: ManuallyDrop::new(None),
                ppFutureSurfacesRight: std::ptr::null_mut(),
            };
            let mut streams = [stream];
            let r = self
                .vctx
                .VideoProcessorBlt(&self.vp, &self.output_view, 0, &streams);
            ManuallyDrop::drop(&mut streams[0].pInputSurface);
            r.map_err(|e| hr_err("VideoProcessorBlt", e))
        }
    }
}

/// Per desktop-texture-size state: how a frame becomes the output picture.
struct Pipeline {
    src: (u32, u32),
    format: DXGI_FORMAT,
    out: (u32, u32),
    gpu: Option<VideoScaler>,
    /// The video processor's first picture was compared with the CPU path (drivers differ in color handling).
    gpu_checked: bool,
    cpu: Option<Scaler>,
    staging: ID3D11Texture2D,
}

struct Duplication {
    dup: IDXGIOutputDuplication,
    turns: u8,
    sysmem: bool,
    pipeline: Option<Pipeline>,
}

pub struct DxgiCapturer {
    display: u32,
    gdi_name: String,
    origin: (i32, i32),
    disp_size: (u32, u32),
    max_width: u32,
    show_cursor: bool,
    interval: Duration,
    next_at: Instant,
    dev: Option<Device>,
    dup: Option<Duplication>,
    size: (u32, u32),
    buf: Vec<u8>,
    rot: Vec<u8>,
    mapped: Option<ID3D11Texture2D>,
    have_frame: bool,
    retry_at: Option<Instant>,
    lost_since: Option<Instant>,
    cursor: Option<super::cursor::WinCursor>,
    use_gpu: bool,
    /// Time spent turning the last acquired frame into the output picture.
    process_time: Duration,
}

// SAFETY: the D3D11 device is free threaded; the immediate context, the duplication and the mapped staging texture
// are only touched through `&mut self`.
unsafe impl Send for DxgiCapturer {}

impl DxgiCapturer {
    pub fn new(opts: &CaptureOptions) -> Result<Self> {
        let mon = display::find(opts.display)?;
        let _dpi = super::DpiScope::enter();
        let mut c = Self {
            display: mon.info.id,
            gdi_name: mon.gdi_name.clone(),
            origin: (mon.info.x, mon.info.y),
            disp_size: (mon.info.width, mon.info.height),
            max_width: opts.max_width,
            show_cursor: opts.show_cursor,
            interval: if opts.fps > 0 {
                Duration::from_secs(1) / opts.fps
            } else {
                Duration::ZERO
            },
            next_at: Instant::now(),
            dev: None,
            dup: None,
            size: scale::fit(mon.info.width, mon.info.height, opts.max_width),
            buf: Vec::new(),
            rot: Vec::new(),
            mapped: None,
            have_frame: false,
            retry_at: None,
            lost_since: None,
            cursor: opts.show_cursor.then(super::cursor::WinCursor::new),
            use_gpu: std::env::var_os("RC_DXGI_CPU_SCALE").is_none(),
            process_time: Duration::ZERO,
        };
        c.dev = Some(open_device(&c.gdi_name)?);
        match c.open_duplication() {
            Ok(()) => {}
            Err(OpenError::Transient(code)) => {
                tracing::info!(
                    "desktop duplication not available yet ({code}), retrying while capturing"
                );
            }
            Err(OpenError::Fatal(e)) => return Err(e),
        }
        Ok(c)
    }

    /// Disables the GPU video processor (tests compare both paths).
    #[cfg(test)]
    pub fn set_gpu(&mut self, on: bool) {
        self.use_gpu = on;
        if let Some(d) = &mut self.dup {
            d.pipeline = None;
        }
    }

    #[cfg(test)]
    pub fn process_time(&self) -> Duration {
        self.process_time
    }

    #[cfg(test)]
    pub fn has_video_device(&self) -> bool {
        self.dev.as_ref().is_some_and(|d| d.video)
    }

    #[cfg(test)]
    pub fn uses_gpu(&self) -> Option<bool> {
        self.dup
            .as_ref()?
            .pipeline
            .as_ref()
            .map(|p| p.gpu.is_some())
    }

    fn open_duplication(&mut self) -> std::result::Result<(), OpenError> {
        if self.dev.is_none() {
            // Look the monitor up again by its stable id: its GDI name can change when displays come and go.
            let mon = display::find(self.display).map_err(OpenError::Fatal)?;
            self.gdi_name = mon.gdi_name;
            match open_device(&self.gdi_name) {
                Ok(d) => self.dev = Some(d),
                Err(e) => {
                    tracing::debug!("{e}");
                    return Err(OpenError::Transient(DXGI_ERROR_NOT_FOUND));
                }
            }
        }
        let dev = self.dev.as_ref().unwrap();
        super::attach_input_desktop();
        let created = unsafe {
            dev.output
                .cast::<IDXGIOutput5>()
                .and_then(|o5| o5.DuplicateOutput1(&dev.device, 0, &[DXGI_FORMAT_B8G8R8A8_UNORM]))
                .or_else(|_| dev.output.DuplicateOutput(&dev.device))
        };
        let dup = match created {
            Ok(d) => d,
            Err(e) => {
                if e.code() == DXGI_ERROR_DEVICE_REMOVED || e.code() == DXGI_ERROR_DEVICE_RESET {
                    self.dev = None;
                }
                return Err(if is_transient(e.code()) {
                    OpenError::Transient(e.code())
                } else {
                    OpenError::Fatal(hr_err("DuplicateOutput", e))
                });
            }
        };
        let dev = self.dev.as_ref().unwrap();
        let desc = unsafe { dup.GetDesc() };
        let out_desc =
            unsafe { dev.output.GetDesc() }.map_err(|e| OpenError::Fatal(hr_err("GetDesc", e)))?;
        let r = out_desc.DesktopCoordinates;
        self.origin = (r.left, r.top);
        self.disp_size = ((r.right - r.left) as u32, (r.bottom - r.top) as u32);
        self.size = scale::fit(self.disp_size.0, self.disp_size.1, self.max_width);
        self.dup = Some(Duplication {
            dup,
            turns: rotation_quarter_turns(desc.Rotation),
            sysmem: desc.DesktopImageInSystemMemory.as_bool(),
            pipeline: None,
        });
        self.have_frame = false;
        Ok(())
    }

    fn unmap(&mut self) {
        if let (Some(tex), Some(dev)) = (self.mapped.take(), &self.dev) {
            unsafe { dev.ctx.Unmap(&tex, 0) };
        }
    }

    fn drop_duplication(&mut self, code: ::windows::core::HRESULT) {
        self.unmap();
        self.dup = None;
        if code == DXGI_ERROR_DEVICE_REMOVED || code == DXGI_ERROR_DEVICE_RESET {
            self.dev = None;
        }
    }

    fn pipeline_for(&mut self, src_w: u32, src_h: u32, format: DXGI_FORMAT) -> Result<()> {
        let dup = self.dup.as_mut().unwrap();
        if let Some(p) = &dup.pipeline
            && p.src == (src_w, src_h)
            && p.format == format
        {
            return Ok(());
        }
        let dev = self.dev.as_ref().unwrap();
        let (rw, rh) = rotated(src_w, src_h, dup.turns);
        let out = scale::fit(rw, rh, self.max_width);
        let bgra =
            format == DXGI_FORMAT_B8G8R8A8_UNORM || format == DXGI_FORMAT_B8G8R8A8_UNORM_SRGB;
        let needs_processing = out != (rw & !1, rh & !1) || dup.turns != 0 || !bgra;
        let gpu = if needs_processing && !dup.sysmem && dev.video && (self.use_gpu || !bgra) {
            match VideoScaler::new(
                &dev.device,
                &dev.ctx,
                src_w,
                src_h,
                format,
                out.0,
                out.1,
                dup.turns,
            ) {
                Ok(v) => Some(v),
                Err(e) => {
                    tracing::debug!("video processor unavailable, scaling on the CPU: {e}");
                    None
                }
            }
        } else {
            None
        };
        if gpu.is_none() && !bgra {
            return Err(MediaError::Unsupported(
                "desktop format other than BGRA without a video processor",
            ));
        }
        let cpu =
            (gpu.is_none() && out != (rw & !1, rh & !1)).then(|| Scaler::new(rw, rh, out.0, out.1));
        let staging = if gpu.is_some() {
            staging(&dev.device, out.0, out.1)?
        } else {
            staging(&dev.device, src_w, src_h)?
        };
        self.size = out;
        let gpu_checked = gpu.is_none() || !bgra;
        dup.pipeline = Some(Pipeline {
            src: (src_w, src_h),
            format,
            out,
            gpu,
            gpu_checked,
            cpu,
            staging,
        });
        Ok(())
    }

    /// Switches to CPU scaling. The duplication is created again so the next call gets a complete picture even
    /// when nothing changes on screen.
    fn disable_gpu(&mut self) {
        self.use_gpu = false;
        self.unmap();
        self.dup = None;
    }

    /// Compares the video processor's output with the CPU path on the same desktop picture (`full`, a staging copy).
    fn gpu_matches_cpu(&mut self, full: &ID3D11Texture2D) -> bool {
        let dev = self.dev.as_ref().unwrap();
        let d = self.dup.as_mut().unwrap();
        let turns = d.turns;
        let p = d.pipeline.as_mut().unwrap();
        p.gpu_checked = true;
        let ((sw, sh), (ow, oh)) = (p.src, p.out);
        let read = |tex: &ID3D11Texture2D, w: u32, h: u32| -> Option<Vec<u8>> {
            let mut m = D3D11_MAPPED_SUBRESOURCE::default();
            unsafe { dev.ctx.Map(tex, 0, D3D11_MAP_READ, 0, Some(&mut m)) }.ok()?;
            let mut out = Vec::with_capacity(w as usize * h as usize * 4);
            for y in 0..h as usize {
                let row = unsafe {
                    std::slice::from_raw_parts(
                        (m.pData as *const u8).add(y * m.RowPitch as usize),
                        w as usize * 4,
                    )
                };
                out.extend_from_slice(row);
            }
            unsafe { dev.ctx.Unmap(tex, 0) };
            Some(out)
        };
        let (Some(gpu), Some(src)) = (read(&p.staging, ow, oh), read(full, sw, sh)) else {
            return false;
        };
        let mut rot = Vec::new();
        let (img, iw, ih) = if turns != 0 {
            let (rw, rh) = rotate(&src, sw as usize * 4, sw, sh, turns, &mut rot);
            (&rot, rw, rh)
        } else {
            (&src, sw, sh)
        };
        let mut cpu = vec![0u8; ow as usize * oh as usize * 4];
        Scaler::new(iw, ih, ow, oh).scale(img, iw as usize * 4, &mut cpu, ow as usize * 4);
        let diff: u64 = gpu
            .as_chunks::<4>()
            .0
            .iter()
            .zip(cpu.as_chunks::<4>().0)
            .map(|(a, b)| (0..3).map(|c| a[c].abs_diff(b[c]) as u64).sum::<u64>())
            .sum();
        let mean = diff as f64 / (ow as f64 * oh as f64 * 3.0);
        if mean > 6.0 {
            tracing::warn!(
                "video processor output differs from the CPU path ({mean:.1}), scaling on the CPU"
            );
            return false;
        }
        tracing::debug!("video processor matches the CPU path ({mean:.2})");
        true
    }

    fn draw_cursor(&mut self, w: u32, h: u32, stride: usize) {
        let Some(cur) = &mut self.cursor else { return };
        let Ok(state) = cur.poll() else { return };
        if !state.visible {
            return;
        }
        let Ok(Some(img)) = cur.image(state.shape_id) else {
            return;
        };
        let s = w as f32 / self.disp_size.0.max(1) as f32;
        let x = (state.x - self.origin.0 - img.hot_x as i32) as f32 * s;
        let y = (state.y - self.origin.1 - img.hot_y as i32) as f32 * s;
        scale::blend_rgba(
            &mut self.buf,
            stride,
            w,
            h,
            &img.rgba,
            img.width as u32,
            img.height as u32,
            x,
            y,
            s,
        );
    }

    fn release(&self) {
        if let Some(d) = &self.dup {
            unsafe {
                let _ = d.dup.ReleaseFrame();
            }
        }
    }
}

enum OpenError {
    Transient(::windows::core::HRESULT),
    Fatal(MediaError),
}

impl Drop for DxgiCapturer {
    fn drop(&mut self) {
        self.unmap();
    }
}

impl Capturer for DxgiCapturer {
    fn display(&self) -> u32 {
        self.display
    }

    fn size(&self) -> (u32, u32) {
        self.size
    }

    fn next(&mut self, timeout: Duration) -> Result<Captured<'_>> {
        self.unmap();
        let start = Instant::now();
        let deadline = start + timeout;
        if self.next_at > start {
            if self.next_at > deadline {
                std::thread::sleep(deadline - start);
                return Ok(Captured::Timeout);
            }
            std::thread::sleep(self.next_at - start);
        }
        let _dpi = super::DpiScope::enter();

        if self.dup.is_none() {
            if let Some(at) = self.retry_at
                && Instant::now() < at
            {
                std::thread::sleep(at.min(deadline).saturating_duration_since(Instant::now()));
                return Ok(Captured::Timeout);
            }
            match self.open_duplication() {
                Ok(()) => {
                    self.retry_at = None;
                    self.lost_since = None;
                }
                Err(OpenError::Transient(_)) => {
                    let since = *self.lost_since.get_or_insert_with(Instant::now);
                    if since.elapsed() > Duration::from_secs(2) {
                        // The display topology may have changed: enumerate adapters and outputs again.
                        self.dev = None;
                        self.lost_since = Some(Instant::now());
                    }
                    self.retry_at = Some(Instant::now() + Duration::from_millis(250));
                    std::thread::sleep(
                        Duration::from_millis(50)
                            .min(deadline.saturating_duration_since(Instant::now())),
                    );
                    return Ok(Captured::Timeout);
                }
                Err(OpenError::Fatal(e)) => return Err(e),
            }
        }

        let resource = loop {
            let wait_ms = deadline
                .saturating_duration_since(Instant::now())
                .as_millis()
                .min(u32::MAX as u128) as u32;
            let mut info = DXGI_OUTDUPL_FRAME_INFO::default();
            let mut resource: Option<IDXGIResource> = None;
            let dup = &self.dup.as_ref().unwrap().dup;
            if let Err(e) = unsafe { dup.AcquireNextFrame(wait_ms, &mut info, &mut resource) } {
                if e.code() == DXGI_ERROR_WAIT_TIMEOUT {
                    return Ok(Captured::Timeout);
                }
                if is_lost(e.code()) {
                    tracing::debug!("desktop duplication lost ({}), re-creating", e.code());
                    self.drop_duplication(e.code());
                    return Ok(Captured::Timeout);
                }
                return Err(hr_err("AcquireNextFrame", e));
            }
            // LastPresentTime 0: only the pointer moved, the desktop image is not (or not yet) there.
            if info.LastPresentTime != 0 {
                break resource;
            }
            drop(resource);
            self.release();
            if self.have_frame {
                return Ok(Captured::Unchanged);
            }
            if Instant::now() >= deadline {
                return Ok(Captured::Timeout);
            }
        };
        let now = Instant::now();
        self.next_at =
            (self.next_at + self.interval).clamp(now + self.interval / 2, now + self.interval);
        let captured_at = Instant::now();
        let result = self.process(resource);
        self.process_time = captured_at.elapsed();
        match result {
            Ok(Some(frame)) => {
                self.have_frame = true;
                let (w, h, stride, ptr, len) = frame;
                let bgra = unsafe { std::slice::from_raw_parts(ptr, len) };
                Ok(Captured::Frame(FrameRef {
                    width: w,
                    height: h,
                    stride,
                    bgra,
                    captured_at,
                }))
            }
            Ok(None) => Ok(Captured::Timeout),
            Err(e) => Err(e),
        }
    }
}

type RawFrame = (u32, u32, usize, *const u8, usize);

impl DxgiCapturer {
    /// Turns the acquired frame into the output picture. Releases the frame in every case.
    fn process(&mut self, resource: Option<IDXGIResource>) -> Result<Option<RawFrame>> {
        let sysmem = self.dup.as_ref().unwrap().sysmem;
        if sysmem {
            let r = self.process_sysmem();
            self.release();
            return r.map(Some);
        }
        let Some(resource) = resource else {
            self.release();
            return Ok(None);
        };
        let tex: ID3D11Texture2D = match resource.cast() {
            Ok(t) => t,
            Err(e) => {
                self.release();
                return Err(hr_err("desktop texture", e));
            }
        };
        let mut desc = D3D11_TEXTURE2D_DESC::default();
        unsafe { tex.GetDesc(&mut desc) };
        if let Err(e) = self.pipeline_for(desc.Width, desc.Height, desc.Format) {
            self.release();
            return Err(e);
        }
        let dev = self.dev.as_ref().unwrap();
        let p = self.dup.as_ref().unwrap().pipeline.as_ref().unwrap();
        let reference = match (&p.gpu, p.gpu_checked) {
            (Some(_), false) => {
                staging(&dev.device, desc.Width, desc.Height)
                    .ok()
                    .inspect(|full| unsafe {
                        dev.ctx.CopyResource(full, &tex);
                    })
            }
            _ => None,
        };
        let copied = match &p.gpu {
            Some(g) => g
                .run(&dev.ctx, &tex)
                .map(|_| unsafe { dev.ctx.CopyResource(&p.staging, &g.output) }),
            None => {
                unsafe { dev.ctx.CopyResource(&p.staging, &tex) };
                Ok(())
            }
        };
        drop(tex);
        drop(resource);
        if let Err(e) = copied {
            self.release();
            tracing::warn!("video processor failed, scaling on the CPU from now on: {e}");
            self.disable_gpu();
            return Ok(None);
        }
        if let Some(full) = reference
            && !self.gpu_matches_cpu(&full)
        {
            self.release();
            self.disable_gpu();
            return Ok(None);
        }

        let dev = self.dev.as_ref().unwrap();
        let p = self.dup.as_ref().unwrap().pipeline.as_ref().unwrap();
        let mut map = D3D11_MAPPED_SUBRESOURCE::default();
        // The copies above are only queued, and the desktop image may change as soon as the frame is released:
        // release it once Map has waited for them, or the picture mixes two desktop updates.
        let mapped = unsafe {
            dev.ctx
                .Map(&p.staging, 0, D3D11_MAP_READ, 0, Some(&mut map))
        };
        self.release();
        mapped.map_err(|e| hr_err("Map", e))?;
        let pitch = map.RowPitch as usize;
        let ptr = map.pData as *const u8;
        let turns = self.dup.as_ref().unwrap().turns;
        let (out_w, out_h) = p.out;

        if p.gpu.is_some() || (turns == 0 && p.cpu.is_none()) {
            let len = pitch * (out_h as usize - 1) + out_w as usize * 4;
            self.mapped = Some(p.staging.clone());
            if self.show_cursor {
                let src = unsafe { std::slice::from_raw_parts(ptr, len) };
                self.buf.resize(out_w as usize * 4 * out_h as usize, 0);
                scale::copy_opaque(
                    src,
                    pitch,
                    &mut self.buf,
                    out_w as usize * 4,
                    out_w as usize,
                    out_h as usize,
                );
                self.unmap();
                self.draw_cursor(out_w, out_h, out_w as usize * 4);
                return Ok(Some((
                    out_w,
                    out_h,
                    out_w as usize * 4,
                    self.buf.as_ptr(),
                    self.buf.len(),
                )));
            }
            return Ok(Some((out_w, out_h, pitch, ptr, len)));
        }

        let (sw, sh) = p.src;
        let src =
            unsafe { std::slice::from_raw_parts(ptr, pitch * (sh as usize - 1) + sw as usize * 4) };
        let staging = p.staging.clone();
        let r = self.cpu_finish(src, pitch, sw, sh, turns);
        unsafe { self.dev.as_ref().unwrap().ctx.Unmap(&staging, 0) };
        Ok(Some(r))
    }

    fn process_sysmem(&mut self) -> Result<RawFrame> {
        let d = self.dup.as_ref().unwrap();
        let rect =
            unsafe { d.dup.MapDesktopSurface() }.map_err(|e| hr_err("MapDesktopSurface", e))?;
        let desc = unsafe { d.dup.GetDesc() };
        let (sw, sh) = (desc.ModeDesc.Width, desc.ModeDesc.Height);
        let (sw, sh) = if d.turns % 2 == 1 { (sh, sw) } else { (sw, sh) };
        let pitch = rect.Pitch as usize;
        let src = unsafe {
            std::slice::from_raw_parts(rect.pBits, pitch * (sh as usize - 1) + sw as usize * 4)
        };
        let turns = d.turns;
        let (rw, rh) = rotated(sw, sh, turns);
        let out = scale::fit(rw, rh, self.max_width);
        let d = self.dup.as_mut().unwrap();
        let reuse = matches!(&d.pipeline, Some(p) if p.src == (sw, sh));
        if !reuse {
            let dev = self.dev.as_ref().unwrap();
            let cpu = (out != (rw & !1, rh & !1)).then(|| Scaler::new(rw, rh, out.0, out.1));
            d.pipeline = Some(Pipeline {
                src: (sw, sh),
                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                out,
                gpu: None,
                gpu_checked: true,
                cpu,
                staging: staging(&dev.device, 2, 2)?,
            });
            self.size = out;
        }
        let r = self.cpu_finish(src, pitch, sw, sh, turns);
        unsafe {
            let _ = self.dup.as_ref().unwrap().dup.UnMapDesktopSurface();
        }
        Ok(r)
    }

    /// CPU path: rotate, scale or copy `src` into `self.buf`.
    fn cpu_finish(&mut self, src: &[u8], pitch: usize, sw: u32, sh: u32, turns: u8) -> RawFrame {
        let p = self.dup.as_ref().unwrap().pipeline.as_ref().unwrap();
        let (out_w, out_h) = p.out;
        let ostride = out_w as usize * 4;
        self.buf.resize(ostride * out_h as usize, 0);
        let (img, istride, iw, ih): (&[u8], usize, u32, u32) = if turns != 0 {
            let (rw, rh) = rotate(src, pitch, sw, sh, turns, &mut self.rot);
            (&self.rot, rw as usize * 4, rw, rh)
        } else {
            (src, pitch, sw, sh)
        };
        match &p.cpu {
            Some(s) => s.scale(img, istride, &mut self.buf, ostride),
            None => scale::copy_opaque(
                img,
                istride,
                &mut self.buf,
                ostride,
                out_w.min(iw) as usize,
                out_h.min(ih) as usize,
            ),
        }
        if self.show_cursor {
            self.draw_cursor(out_w, out_h, ostride);
        }
        (out_w, out_h, ostride, self.buf.as_ptr(), self.buf.len())
    }
}

#[cfg(test)]
mod unit {
    use super::*;

    /// 3x2 picture with distinct pixels; after rotating, check where the corners went.
    #[test]
    fn windows_rotation_matches_dxgi_orientation() {
        let px = |i: u8| [i, i, i, 255];
        let src: Vec<u8> = (0..6).flat_map(px).collect();
        let at = |buf: &[u8], w: u32, x: u32, y: u32| buf[((y * w + x) * 4) as usize];
        let mut out = Vec::new();
        // ROTATE90: the desktop image is turned clockwise, its top-left corner ends up top-right.
        assert_eq!(rotate(&src, 12, 3, 2, 1, &mut out), (2, 3));
        assert_eq!(
            (at(&out, 2, 1, 0), at(&out, 2, 0, 0), at(&out, 2, 1, 2)),
            (0, 3, 2)
        );
        assert_eq!(rotate(&src, 12, 3, 2, 2, &mut out), (3, 2));
        assert_eq!((at(&out, 3, 2, 1), at(&out, 3, 0, 0)), (0, 5));
        // ROTATE270: counter-clockwise, top-left ends up bottom-left.
        assert_eq!(rotate(&src, 12, 3, 2, 3, &mut out), (2, 3));
        assert_eq!((at(&out, 2, 0, 2), at(&out, 2, 1, 0)), (0, 5));
        assert_eq!(rotation_quarter_turns(DXGI_MODE_ROTATION_ROTATE90), 1);
        assert_eq!(rotation_quarter_turns(DXGI_MODE_ROTATION_IDENTITY), 0);
    }
}
