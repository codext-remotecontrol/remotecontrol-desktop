//! An emulated hardware H.264 encoder MFT for tests, since no CI runner has a GPU: the asynchronous contract of
//! NVENC / Quick Sync / AMF around the synchronous Microsoft encoder. It is locked until `MF_TRANSFORM_ASYNC_UNLOCK`,
//! asks for input with `METransformNeedInput`, announces output `lag` frames late (and, with `delay`, from another
//! thread after the call returned) with `METransformHaveOutput`, asks for more input only once output was taken,
//! reports a stream change before the first output, refuses (and counts) calls not backed by an event the client
//! has read, provides its own output samples and can be switched to fail in the ways drivers do.

use std::collections::VecDeque;
use std::mem::ManuallyDrop;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use ::windows::Win32::Foundation::{E_FAIL, E_INVALIDARG, E_NOTIMPL, E_UNEXPECTED, S_OK};
use ::windows::Win32::Graphics::Dxgi::DXGI_ERROR_DEVICE_REMOVED;
use ::windows::Win32::Media::MediaFoundation::*;
use ::windows::Win32::System::Com::IStream;
use ::windows::Win32::System::Com::StructuredStorage::PROPVARIANT;
use ::windows::Win32::System::Variant::VARIANT;
use ::windows::core::{Error, GUID, HRESULT, IUnknown, Interface, Ref, implement};

use super::encoder::{MfEncoder, Opener, Output, activates, ensure_mf, process_output};
use super::win_err;
use crate::MediaError;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fault {
    None,
    /// `SetInputType` refuses the NV12 type.
    RejectInputType,
    /// `ProcessInput` fails as after a device loss.
    FailInput,
    FailOutput,
    /// An `MEError` event instead of output.
    ErrorEvent,
    /// Takes input, then no events at all.
    Stall,
    /// Keeps asking for input, never delivers output.
    SwallowOutput,
    /// Accepts `CODECAPI_AVEncVideoForceKeyFrame` and does nothing.
    IgnoreKeyRequests,
}

struct Control {
    fault: Mutex<Fault>,
    violations: AtomicU32,
    stream_changes: AtomicU32,
}

/// The test's handle: opens encoders around new emulated MFTs and switches their faults.
pub struct FakeHw {
    ctl: Arc<Control>,
    lag: usize,
    delay: Duration,
}

impl FakeHw {
    /// `None` without the Microsoft software encoder.
    pub fn new(lag: usize, delay: Duration) -> Option<Self> {
        ensure_mf().ok()?;
        if activates(false).ok()?.is_empty() {
            return None;
        }
        Some(Self {
            ctl: Arc::new(Control {
                fault: Mutex::new(Fault::None),
                violations: AtomicU32::new(0),
                stream_changes: AtomicU32::new(0),
            }),
            lag,
            delay,
        })
    }

    pub fn set(&self, fault: Fault) {
        *self.ctl.fault.lock().unwrap() = fault;
    }

    /// Calls the asynchronous contract does not allow.
    pub fn violations(&self) -> u32 {
        self.ctl.violations.load(Ordering::Relaxed)
    }

    pub fn stream_changes(&self) -> u32 {
        self.ctl.stream_changes.load(Ordering::Relaxed)
    }

    pub fn opener(&self) -> Opener {
        let (ctl, lag, delay) = (self.ctl.clone(), self.lag, self.delay);
        Box::new(move |cfg| {
            ensure_mf()?;
            let a = activates(false)?
                .into_iter()
                .next()
                .ok_or(MediaError::Unsupported(
                    "no Media Foundation software encoder",
                ))?;
            let inner: IMFTransform =
                unsafe { a.ActivateObject() }.map_err(|e| win_err("ActivateObject", e))?;
            let mft = FakeMft::create(inner, ctl.clone(), lag, delay)
                .map_err(|e| win_err("fake MFT", e))?;
            MfEncoder::start(mft, Some(a), "emulated hardware MFT".into(), cfg)
        })
    }
}

#[implement(IMFTransform, IMFMediaEventGenerator, IMFShutdown, ICodecAPI)]
struct FakeMft {
    ctl: Arc<Control>,
    lag: usize,
    delay: Duration,
    st: Arc<Mutex<State>>,
}

struct State {
    inner: IMFTransform,
    codec: ICodecAPI,
    queue: IMFMediaEventQueue,
    attrs: IMFAttributes,
    streaming: bool,
    /// Announced and not yet answered, and of these the ones the client has read.
    need: u32,
    have: u32,
    need_seen: u32,
    have_seen: u32,
    /// Output of the last inputs, announced `lag` inputs later.
    held: VecDeque<Vec<IMFSample>>,
    ready: VecDeque<IMFSample>,
    changed: bool,
    awaiting_type: bool,
    dead: bool,
    shut: bool,
}

// SAFETY: free-threaded Media Foundation objects, only touched under the mutex.
unsafe impl Send for State {}

impl State {
    fn event(&self, ty: MF_EVENT_TYPE, hr: HRESULT) {
        unsafe {
            let _ =
                self.queue
                    .QueueEventParamVar(ty.0 as u32, &GUID::zeroed(), hr, std::ptr::null());
        }
    }

    fn top_up(&mut self, depth: usize) {
        if !self.streaming || self.dead {
            return;
        }
        while (self.need as usize) + self.held.len() + self.ready.len() < depth {
            self.need += 1;
            self.event(METransformNeedInput, S_OK);
        }
    }

    fn release(&mut self, lag: usize) {
        while self.held.len() > lag {
            for s in self.held.pop_front().unwrap() {
                self.ready.push_back(s);
                self.have += 1;
                self.event(METransformHaveOutput, S_OK);
            }
        }
    }
}

impl FakeMft {
    fn create(
        inner: IMFTransform,
        ctl: Arc<Control>,
        lag: usize,
        delay: Duration,
    ) -> ::windows::core::Result<IMFTransform> {
        unsafe {
            let codec = inner.cast::<ICodecAPI>()?;
            let queue = MFCreateEventQueue()?;
            let mut attrs = None;
            MFCreateAttributes(&mut attrs, 4)?;
            let attrs = attrs.ok_or_else(|| Error::from_hresult(E_FAIL))?;
            attrs.SetUINT32(&MF_TRANSFORM_ASYNC, 1)?;
            attrs.SetUINT32(&MFT_SUPPORT_DYNAMIC_FORMAT_CHANGE, 1)?;
            Ok(Self {
                ctl,
                lag,
                delay,
                st: Arc::new(Mutex::new(State {
                    inner,
                    codec,
                    queue,
                    attrs,
                    streaming: false,
                    need: 0,
                    have: 0,
                    need_seen: 0,
                    have_seen: 0,
                    held: VecDeque::new(),
                    ready: VecDeque::new(),
                    changed: false,
                    awaiting_type: false,
                    dead: false,
                    shut: false,
                })),
            }
            .into())
        }
    }

    fn fault(&self) -> Fault {
        *self.ctl.fault.lock().unwrap()
    }

    fn depth(&self) -> usize {
        self.lag + 1
    }

    fn broken(&self, what: &str, hr: HRESULT) -> Error {
        self.ctl.violations.fetch_add(1, Ordering::Relaxed);
        eprintln!("emulated hardware MFT: {what}");
        Error::from_hresult(hr)
    }

    /// The state, once the client unlocked the MFT.
    fn unlocked(&self) -> ::windows::core::Result<MutexGuard<'_, State>> {
        let st = self.st.lock().unwrap();
        if st.shut {
            return Err(Error::from_hresult(MF_E_SHUTDOWN));
        }
        if unsafe { st.attrs.GetUINT32(&MF_TRANSFORM_ASYNC_UNLOCK) }.unwrap_or(0) == 0 {
            drop(st);
            return Err(self.broken(
                "used before MF_TRANSFORM_ASYNC_UNLOCK",
                MF_E_TRANSFORM_ASYNC_LOCKED,
            ));
        }
        Ok(st)
    }

    /// The client read `ev`: it may answer it now.
    fn seen(&self, ev: &IMFMediaEvent) {
        let ty = unsafe { ev.GetType() }.unwrap_or(0);
        let mut st = self.st.lock().unwrap();
        if ty == METransformNeedInput.0 as u32 {
            st.need_seen += 1;
        } else if ty == METransformHaveOutput.0 as u32 {
            st.have_seen += 1;
        }
    }

    fn queue(&self) -> IMFMediaEventQueue {
        self.st.lock().unwrap().queue.clone()
    }

    fn codec(&self) -> ICodecAPI {
        self.st.lock().unwrap().codec.clone()
    }
}

fn media(e: MediaError) -> Error {
    eprintln!("emulated hardware MFT: {e}");
    Error::from_hresult(E_FAIL)
}

impl IMFTransform_Impl for FakeMft_Impl {
    fn GetStreamLimits(
        &self,
        pdwinputminimum: *mut u32,
        pdwinputmaximum: *mut u32,
        pdwoutputminimum: *mut u32,
        pdwoutputmaximum: *mut u32,
    ) -> ::windows::core::Result<()> {
        let st = self.unlocked()?;
        unsafe {
            st.inner.GetStreamLimits(
                pdwinputminimum,
                pdwinputmaximum,
                pdwoutputminimum,
                pdwoutputmaximum,
            )
        }
    }

    fn GetStreamCount(
        &self,
        pcinputstreams: *mut u32,
        pcoutputstreams: *mut u32,
    ) -> ::windows::core::Result<()> {
        let st = self.unlocked()?;
        unsafe { st.inner.GetStreamCount(pcinputstreams, pcoutputstreams) }
    }

    fn GetStreamIDs(
        &self,
        dwinputidarraysize: u32,
        pdwinputids: *mut u32,
        dwoutputidarraysize: u32,
        pdwoutputids: *mut u32,
    ) -> ::windows::core::Result<()> {
        let st = self.unlocked()?;
        if pdwinputids.is_null() || pdwoutputids.is_null() {
            return Err(Error::from_hresult(E_INVALIDARG));
        }
        unsafe {
            st.inner.GetStreamIDs(
                std::slice::from_raw_parts_mut(pdwinputids, dwinputidarraysize as usize),
                std::slice::from_raw_parts_mut(pdwoutputids, dwoutputidarraysize as usize),
            )
        }
    }

    fn GetInputStreamInfo(
        &self,
        dwinputstreamid: u32,
        pstreaminfo: *mut MFT_INPUT_STREAM_INFO,
    ) -> ::windows::core::Result<()> {
        let st = self.unlocked()?;
        unsafe { st.inner.GetInputStreamInfo(dwinputstreamid, pstreaminfo) }
    }

    fn GetOutputStreamInfo(
        &self,
        dwoutputstreamid: u32,
    ) -> ::windows::core::Result<MFT_OUTPUT_STREAM_INFO> {
        let st = self.unlocked()?;
        let mut info = unsafe { st.inner.GetOutputStreamInfo(dwoutputstreamid) }?;
        info.dwFlags |= MFT_OUTPUT_STREAM_PROVIDES_SAMPLES.0 as u32;
        Ok(info)
    }

    fn GetAttributes(&self) -> ::windows::core::Result<IMFAttributes> {
        Ok(self.st.lock().unwrap().attrs.clone())
    }

    fn GetInputStreamAttributes(&self, _: u32) -> ::windows::core::Result<IMFAttributes> {
        Err(Error::from_hresult(E_NOTIMPL))
    }

    fn GetOutputStreamAttributes(&self, _: u32) -> ::windows::core::Result<IMFAttributes> {
        Err(Error::from_hresult(E_NOTIMPL))
    }

    fn DeleteInputStream(&self, _: u32) -> ::windows::core::Result<()> {
        Err(Error::from_hresult(E_NOTIMPL))
    }

    fn AddInputStreams(&self, _: u32, _: *const u32) -> ::windows::core::Result<()> {
        Err(Error::from_hresult(E_NOTIMPL))
    }

    fn GetInputAvailableType(
        &self,
        dwinputstreamid: u32,
        dwtypeindex: u32,
    ) -> ::windows::core::Result<IMFMediaType> {
        let st = self.unlocked()?;
        unsafe { st.inner.GetInputAvailableType(dwinputstreamid, dwtypeindex) }
    }

    fn GetOutputAvailableType(
        &self,
        dwoutputstreamid: u32,
        dwtypeindex: u32,
    ) -> ::windows::core::Result<IMFMediaType> {
        let st = self.unlocked()?;
        if !st.streaming {
            return unsafe {
                st.inner
                    .GetOutputAvailableType(dwoutputstreamid, dwtypeindex)
            };
        }
        if dwtypeindex > 0 {
            return Err(Error::from_hresult(MF_E_NO_MORE_TYPES));
        }
        unsafe { st.inner.GetOutputCurrentType(dwoutputstreamid) }
    }

    fn SetInputType(
        &self,
        dwinputstreamid: u32,
        ptype: Ref<IMFMediaType>,
        dwflags: u32,
    ) -> ::windows::core::Result<()> {
        let st = self.unlocked()?;
        if self.fault() == Fault::RejectInputType {
            return Err(Error::from_hresult(MF_E_INVALIDMEDIATYPE));
        }
        unsafe {
            st.inner
                .SetInputType(dwinputstreamid, ptype.as_ref(), dwflags)
        }
    }

    fn SetOutputType(
        &self,
        dwoutputstreamid: u32,
        ptype: Ref<IMFMediaType>,
        dwflags: u32,
    ) -> ::windows::core::Result<()> {
        let mut st = self.unlocked()?;
        if !st.streaming {
            return unsafe {
                st.inner
                    .SetOutputType(dwoutputstreamid, ptype.as_ref(), dwflags)
            };
        }
        if !st.awaiting_type {
            drop(st);
            return Err(self.broken("output type set while streaming", MF_E_INVALIDREQUEST));
        }
        let subtype = unsafe { ptype.ok()?.GetGUID(&MF_MT_SUBTYPE) }?;
        if subtype != MFVideoFormat_H264 {
            return Err(Error::from_hresult(MF_E_INVALIDMEDIATYPE));
        }
        st.awaiting_type = false;
        self.ctl.stream_changes.fetch_add(1, Ordering::Relaxed);
        st.have += 1;
        st.event(METransformHaveOutput, S_OK);
        Ok(())
    }

    fn GetInputCurrentType(&self, dwinputstreamid: u32) -> ::windows::core::Result<IMFMediaType> {
        let st = self.unlocked()?;
        unsafe { st.inner.GetInputCurrentType(dwinputstreamid) }
    }

    fn GetOutputCurrentType(&self, dwoutputstreamid: u32) -> ::windows::core::Result<IMFMediaType> {
        let st = self.unlocked()?;
        unsafe { st.inner.GetOutputCurrentType(dwoutputstreamid) }
    }

    fn GetInputStatus(&self, _: u32) -> ::windows::core::Result<u32> {
        Err(Error::from_hresult(E_NOTIMPL))
    }

    fn GetOutputStatus(&self) -> ::windows::core::Result<u32> {
        Err(Error::from_hresult(E_NOTIMPL))
    }

    fn SetOutputBounds(&self, _: i64, _: i64) -> ::windows::core::Result<()> {
        Err(Error::from_hresult(E_NOTIMPL))
    }

    fn ProcessEvent(&self, _: u32, _: Ref<IMFMediaEvent>) -> ::windows::core::Result<()> {
        Err(Error::from_hresult(E_NOTIMPL))
    }

    fn ProcessMessage(
        &self,
        emessage: MFT_MESSAGE_TYPE,
        ulparam: usize,
    ) -> ::windows::core::Result<()> {
        let mut st = self.unlocked()?;
        unsafe { st.inner.ProcessMessage(emessage, ulparam) }?;
        if emessage == MFT_MESSAGE_NOTIFY_START_OF_STREAM {
            st.streaming = true;
        } else if emessage == MFT_MESSAGE_COMMAND_FLUSH {
            st.held.clear();
            st.ready.clear();
            st.have = 0;
            st.have_seen = 0;
        } else if emessage == MFT_MESSAGE_NOTIFY_END_STREAMING {
            st.streaming = false;
        }
        st.top_up(self.depth());
        Ok(())
    }

    fn ProcessInput(
        &self,
        dwinputstreamid: u32,
        psample: Ref<IMFSample>,
        dwflags: u32,
    ) -> ::windows::core::Result<()> {
        let mut st = self.unlocked()?;
        if st.need_seen == 0 {
            drop(st);
            return Err(self.broken(
                "ProcessInput without METransformNeedInput",
                MF_E_NOTACCEPTING,
            ));
        }
        st.need -= 1;
        st.need_seen -= 1;
        match self.fault() {
            Fault::FailInput => return Err(Error::from_hresult(DXGI_ERROR_DEVICE_REMOVED)),
            Fault::ErrorEvent => {
                st.dead = true;
                st.event(MEError, E_FAIL);
                return Ok(());
            }
            Fault::Stall => {
                st.dead = true;
                return Ok(());
            }
            _ => {}
        }
        unsafe {
            st.inner
                .ProcessInput(dwinputstreamid, psample.ok()?, dwflags)
        }?;
        let mut out = Vec::new();
        loop {
            match process_output(&st.inner, 0, 4 << 20).map_err(media)? {
                Output::Sample(s) => out.push(s),
                Output::NeedInput => break,
                Output::TypeChanged | Output::Nothing => {}
            }
        }
        if self.fault() == Fault::SwallowOutput {
            out.clear();
        }
        st.held.push_back(out);
        if self.delay.is_zero() {
            st.release(self.lag);
        } else {
            let (state, lag, delay, depth) = (self.st.clone(), self.lag, self.delay, self.depth());
            std::thread::spawn(move || {
                std::thread::sleep(delay);
                let mut st = state.lock().unwrap();
                st.release(lag);
                st.top_up(depth);
            });
        }
        st.top_up(self.depth());
        Ok(())
    }

    fn ProcessOutput(
        &self,
        _dwflags: u32,
        coutputbuffercount: u32,
        poutputsamples: *mut MFT_OUTPUT_DATA_BUFFER,
        pdwstatus: *mut u32,
    ) -> ::windows::core::Result<()> {
        let mut st = self.unlocked()?;
        if st.have_seen == 0 {
            drop(st);
            return Err(self.broken("ProcessOutput without METransformHaveOutput", E_UNEXPECTED));
        }
        if coutputbuffercount != 1 || poutputsamples.is_null() {
            return Err(Error::from_hresult(E_INVALIDARG));
        }
        st.have -= 1;
        st.have_seen -= 1;
        if self.fault() == Fault::FailOutput {
            return Err(Error::from_hresult(E_FAIL));
        }
        let buffer = unsafe { &mut *poutputsamples };
        if !st.changed {
            // Like Quick Sync: the first output is a format change; it is announced again once the type is set.
            st.changed = true;
            st.awaiting_type = true;
            buffer.dwStatus = MFT_OUTPUT_DATA_BUFFER_FORMAT_CHANGE.0 as u32;
            return Err(Error::from_hresult(MF_E_TRANSFORM_STREAM_CHANGE));
        }
        let Some(sample) = st.ready.pop_front() else {
            drop(st);
            return Err(self.broken("output announced but missing", E_UNEXPECTED));
        };
        if buffer.pSample.is_some() {
            drop(st);
            return Err(self.broken("sample passed although the MFT provides them", E_INVALIDARG));
        }
        buffer.pSample = ManuallyDrop::new(Some(sample));
        buffer.dwStatus = 0;
        if !pdwstatus.is_null() {
            unsafe { *pdwstatus = 0 };
        }
        st.top_up(self.depth());
        Ok(())
    }
}

impl IMFMediaEventGenerator_Impl for FakeMft_Impl {
    fn GetEvent(
        &self,
        dwflags: MEDIA_EVENT_GENERATOR_GET_EVENT_FLAGS,
    ) -> ::windows::core::Result<IMFMediaEvent> {
        let ev = unsafe { self.queue().GetEvent(dwflags.0) }?;
        self.seen(&ev);
        Ok(ev)
    }

    fn BeginGetEvent(
        &self,
        pcallback: Ref<IMFAsyncCallback>,
        punkstate: Ref<IUnknown>,
    ) -> ::windows::core::Result<()> {
        unsafe {
            self.queue()
                .BeginGetEvent(pcallback.as_ref(), punkstate.as_ref())
        }
    }

    fn EndGetEvent(&self, presult: Ref<IMFAsyncResult>) -> ::windows::core::Result<IMFMediaEvent> {
        let ev = unsafe { self.queue().EndGetEvent(presult.as_ref()) }?;
        self.seen(&ev);
        Ok(ev)
    }

    fn QueueEvent(
        &self,
        met: u32,
        guidextendedtype: *const GUID,
        hrstatus: HRESULT,
        pvvalue: *const PROPVARIANT,
    ) -> ::windows::core::Result<()> {
        unsafe {
            self.queue()
                .QueueEventParamVar(met, guidextendedtype, hrstatus, pvvalue)
        }
    }
}

impl IMFShutdown_Impl for FakeMft_Impl {
    fn Shutdown(&self) -> ::windows::core::Result<()> {
        let mut st = self.st.lock().unwrap();
        st.shut = true;
        unsafe {
            let _ = st.queue.Shutdown();
            if let Ok(s) = st.inner.cast::<IMFShutdown>() {
                let _ = s.Shutdown();
            }
        }
        Ok(())
    }

    fn GetShutdownStatus(&self) -> ::windows::core::Result<MFSHUTDOWN_STATUS> {
        if self.st.lock().unwrap().shut {
            Ok(MFSHUTDOWN_COMPLETED)
        } else {
            Err(Error::from_hresult(MF_E_INVALIDREQUEST))
        }
    }
}

impl ICodecAPI_Impl for FakeMft_Impl {
    fn IsSupported(&self, api: *const GUID) -> ::windows::core::Result<()> {
        unsafe { self.codec().IsSupported(api) }
    }

    fn IsModifiable(&self, api: *const GUID) -> HRESULT {
        unsafe { self.codec().IsModifiable(api) }
    }

    fn GetParameterRange(
        &self,
        _: *const GUID,
        _: *mut VARIANT,
        _: *mut VARIANT,
        _: *mut VARIANT,
    ) -> ::windows::core::Result<()> {
        Err(Error::from_hresult(E_NOTIMPL))
    }

    fn GetParameterValues(
        &self,
        _: *const GUID,
        _: *mut *mut VARIANT,
        _: *mut u32,
    ) -> ::windows::core::Result<()> {
        Err(Error::from_hresult(E_NOTIMPL))
    }

    fn GetDefaultValue(&self, api: *const GUID) -> ::windows::core::Result<VARIANT> {
        unsafe { self.codec().GetDefaultValue(api) }
    }

    fn GetValue(&self, api: *const GUID) -> ::windows::core::Result<VARIANT> {
        unsafe { self.codec().GetValue(api) }
    }

    fn SetValue(&self, api: *const GUID, value: *const VARIANT) -> ::windows::core::Result<()> {
        if !api.is_null()
            && unsafe { *api } == CODECAPI_AVEncVideoForceKeyFrame
            && self.fault() == Fault::IgnoreKeyRequests
        {
            return Ok(());
        }
        unsafe { self.codec().SetValue(api, value) }
    }

    fn RegisterForEvent(&self, _: *const GUID, _: isize) -> ::windows::core::Result<()> {
        Err(Error::from_hresult(E_NOTIMPL))
    }

    fn UnregisterForEvent(&self, _: *const GUID) -> ::windows::core::Result<()> {
        Err(Error::from_hresult(E_NOTIMPL))
    }

    fn SetAllDefaults(&self) -> ::windows::core::Result<()> {
        Err(Error::from_hresult(E_NOTIMPL))
    }

    fn SetValueWithNotify(
        &self,
        _: *const GUID,
        _: *const VARIANT,
        _: *mut *mut GUID,
        _: *mut u32,
    ) -> ::windows::core::Result<()> {
        Err(Error::from_hresult(E_NOTIMPL))
    }

    fn SetAllDefaultsWithNotify(
        &self,
        _: *mut *mut GUID,
        _: *mut u32,
    ) -> ::windows::core::Result<()> {
        Err(Error::from_hresult(E_NOTIMPL))
    }

    fn GetAllSettings(&self, _: Ref<IStream>) -> ::windows::core::Result<()> {
        Err(Error::from_hresult(E_NOTIMPL))
    }

    fn SetAllSettings(&self, _: Ref<IStream>) -> ::windows::core::Result<()> {
        Err(Error::from_hresult(E_NOTIMPL))
    }

    fn SetAllSettingsWithNotify(
        &self,
        _: Ref<IStream>,
        _: *mut *mut GUID,
        _: *mut u32,
    ) -> ::windows::core::Result<()> {
        Err(Error::from_hresult(E_NOTIMPL))
    }
}
