//! Captura da webcam pelo Media Foundation (o próprio Windows decodifica e
//! converte para RGB). Roda numa thread separada; o laço principal pega
//! sempre o quadro mais recente.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use windows::Win32::Foundation::HANDLE;
use windows::Win32::Media::KernelStreaming::{
    IKsControl, KSPROPERTY_CAMERACONTROL_AUTO_EXPOSURE_PRIORITY, KSPROPERTY_CAMERACONTROL_FLAGS_MANUAL, KSPROPERTY_CAMERACONTROL_S,
    KSPROPERTY_TYPE_GET, KSPROPERTY_TYPE_SET, PROPSETID_VIDCAP_CAMERACONTROL,
};
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx, CoTaskMemFree};
use windows::Win32::System::Threading::SetEvent;
use windows::core::{Interface, PWSTR};

/// Largura máxima do formato escolhido (mais que isso só deixa o reconhecimento lento).
const MAX_WIDTH: u32 = 1280;

/// Quadro RGB (3 bytes por pixel), espelhado na horizontal, de cima para baixo.
pub struct Frame {
    pub w: usize,
    pub h: usize,
    pub rgb: Vec<u8>,
}

#[derive(Clone, Debug)]
pub struct CameraInfo {
    pub name: String,
    pub w: u32,
    pub h: u32,
    pub fps: f32,
}

struct SendHandle(isize);
unsafe impl Send for SendHandle {}

pub struct Camera {
    pub info: CameraInfo,
    slot: Arc<Mutex<Option<Frame>>>,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
    pub failed: Arc<AtomicBool>,
}

impl Camera {
    /// Abre a câmera `index`; `wake` é um evento do Windows sinalizado a cada quadro novo.
    pub fn open(index: usize, wake: HANDLE) -> Result<Camera, String> {
        let slot = Arc::new(Mutex::new(None));
        let stop = Arc::new(AtomicBool::new(false));
        let failed = Arc::new(AtomicBool::new(false));
        let (tx, rx) = mpsc::channel();
        let (slot2, stop2, failed2) = (slot.clone(), stop.clone(), failed.clone());
        let wake = SendHandle(wake.0 as isize);
        let thread = thread::spawn(move || {
            let wake = HANDLE(wake.0 as *mut _);
            let res = unsafe { capture(index, &tx, &slot2, &stop2, wake) };
            if let Err(e) = res {
                let _ = tx.send(Err(e));
                failed2.store(true, Ordering::SeqCst);
                unsafe {
                    let _ = SetEvent(wake);
                }
            }
        });
        match rx.recv_timeout(Duration::from_secs(15)) {
            Ok(Ok(info)) => Ok(Camera { info, slot, stop, thread: Some(thread), failed }),
            Ok(Err(e)) => Err(e),
            Err(_) => Err("a câmera não respondeu".into()),
        }
    }

    /// O quadro mais recente (se chegou um novo desde a última vez).
    pub fn take(&self) -> Option<Frame> {
        self.slot.lock().ok()?.take()
    }
}

impl Drop for Camera {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

unsafe fn capture(index: usize, tx: &mpsc::Sender<Result<CameraInfo, String>>, slot: &Mutex<Option<Frame>>,
                  stop: &AtomicBool, wake: HANDLE) -> Result<(), String> {
    let e = |what: &str| { let what = what.to_string(); move |err: windows::core::Error| format!("{what}: {err}") };
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        MFStartup(MF_VERSION, MFSTARTUP_FULL).map_err(e("Media Foundation"))?;

        let mut attrs = None;
        MFCreateAttributes(&mut attrs, 1).map_err(e("atributos"))?;
        let attrs = attrs.ok_or("atributos")?;
        attrs.SetGUID(&MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE, &MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_VIDCAP_GUID).map_err(e("atributos"))?;
        let mut list: *mut Option<IMFActivate> = std::ptr::null_mut();
        let mut count = 0u32;
        MFEnumDeviceSources(&attrs, &mut list, &mut count).map_err(e("lista de câmeras"))?;
        if count == 0 {
            return Err("nenhuma câmera encontrada".into());
        }
        let devices = std::slice::from_raw_parts_mut(list, count as usize);
        let chosen = if index < count as usize { devices[index].take() } else { None };
        for d in devices.iter_mut() {
            d.take();
        }
        CoTaskMemFree(Some(list as *const _));
        let act = chosen.ok_or(format!("câmera {index} não existe (há {count})"))?;
        let mut name_p = PWSTR::null();
        let mut len = 0u32;
        let name = if act.GetAllocatedString(&MF_DEVSOURCE_ATTRIBUTE_FRIENDLY_NAME, &mut name_p, &mut len).is_ok() {
            let s = name_p.to_string().unwrap_or_default();
            CoTaskMemFree(Some(name_p.0 as *const _));
            s
        } else {
            "câmera".into()
        };
        let source: IMFMediaSource = act.ActivateObject().map_err(e("abrir a câmera (está sendo usada por outro programa?)"))?;

        let mut rattrs = None;
        MFCreateAttributes(&mut rattrs, 1).map_err(e("atributos"))?;
        let rattrs = rattrs.ok_or("atributos")?;
        rattrs.SetUINT32(&MF_SOURCE_READER_ENABLE_VIDEO_PROCESSING, 1).map_err(e("atributos"))?;
        let reader = MFCreateSourceReaderFromMediaSource(&source, &rattrs).map_err(e("leitor de vídeo"))?;
        let stream = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;

        // formato nativo: o maior (até MAX_WIDTH) que mantenha 25+ quadros por segundo,
        // de preferência sem compressão (MJPG costuma cair para 15 fps com pouca luz)
        let mut best: Option<(f64, IMFMediaType)> = None;
        let mut i = 0;
        while let Ok(mt) = reader.GetNativeMediaType(stream, i) {
            i += 1;
            let size = mt.GetUINT64(&MF_MT_FRAME_SIZE).unwrap_or(0);
            let (w, h) = ((size >> 32) as u32, size as u32);
            let rate = mt.GetUINT64(&MF_MT_FRAME_RATE).unwrap_or(0);
            let fps = (rate >> 32) as f64 / ((rate & 0xffff_ffff) as f64).max(1.0);
            if w == 0 || h == 0 {
                continue;
            }
            let raw = mt.GetGUID(&MF_MT_SUBTYPE).map(|g| g != MFVideoFormat_MJPG).unwrap_or(true);
            let fast = fps >= 24.5 && w <= MAX_WIDTH;
            let score = if fast { 1e7 } else { fps * 1e5 } + if raw { 1e6 } else { 0.0 } + (w.min(MAX_WIDTH) as f64) * 100.0 + fps;
            if best.as_ref().map(|b| score > b.0).unwrap_or(true) {
                best = Some((score, mt));
            }
        }
        if let Some((_, mt)) = &best {
            reader.SetCurrentMediaType(stream, None, mt).map_err(e("formato da câmera"))?;
        }
        let out = MFCreateMediaType().map_err(e("formato RGB"))?;
        out.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video).map_err(e("formato RGB"))?;
        out.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_RGB32).map_err(e("formato RGB"))?;
        reader.SetCurrentMediaType(stream, None, &out).map_err(e("conversão para RGB"))?;
        let cur = reader.GetCurrentMediaType(stream).map_err(e("formato atual"))?;
        let size = cur.GetUINT64(&MF_MT_FRAME_SIZE).map_err(e("tamanho do quadro"))?;
        let (w, h) = ((size >> 32) as usize, (size & 0xffff_ffff) as usize);
        let rate = cur.GetUINT64(&MF_MT_FRAME_RATE).unwrap_or(30 << 32 | 1);
        let fps = (rate >> 32) as f32 / ((rate & 0xffff_ffff) as f32).max(1.0);
        let default_stride = cur.GetUINT32(&MF_MT_DEFAULT_STRIDE).map(|v| v as i32).unwrap_or(-((w * 4) as i32));
        // Com a "prioridade da exposição automática" ligada (o padrão), a câmera
        // alonga a exposição no escuro e cai para 15 fps. Desligada, ela mantém os
        // 30 fps e compensa com ganho; a imagem fica só um pouco mais escura.
        let _priority = source.cast::<IKsControl>().ok().and_then(|ks| {
            let original = exposure_priority(&ks, None)?;
            (original != 0 && exposure_priority(&ks, Some(0)).is_some()).then_some(RestorePriority(ks, original))
        });
        let _ = tx.send(Ok(CameraInfo { name, w: w as u32, h: h as u32, fps }));

        let mut failures = 0;
        while !stop.load(Ordering::SeqCst) {
            let mut flags = 0u32;
            let mut sample: Option<IMFSample> = None;
            if reader.ReadSample(stream, 0, None, Some(&mut flags), None, Some(&mut sample)).is_err() {
                failures += 1;
                if failures > 30 {
                    return Err("a câmera parou de enviar imagens".into());
                }
                std::thread::sleep(Duration::from_millis(30));
                continue;
            }
            if flags & MF_SOURCE_READERF_ENDOFSTREAM.0 as u32 != 0 {
                return Err("a câmera foi desligada".into());
            }
            let Some(sample) = sample else { continue };
            let Ok(buf) = sample.ConvertToContiguousBuffer() else { continue };
            let mut rgb = vec![0u8; w * h * 3];
            let mut copied = false;
            if let Ok(b2) = buf.cast::<IMF2DBuffer>() {
                let mut p = std::ptr::null_mut();
                let mut pitch = 0i32;
                if b2.Lock2D(&mut p, &mut pitch).is_ok() {
                    copy_mirrored(p, pitch as isize, w, h, &mut rgb);
                    let _ = b2.Unlock2D();
                    copied = true;
                }
            }
            if !copied {
                let mut p = std::ptr::null_mut();
                let mut len = 0u32;
                if buf.Lock(&mut p, None, Some(&mut len)).is_ok() {
                    if len as usize >= w * h * 4 {
                        let stride = default_stride as isize;
                        let first = if stride < 0 { p.offset(-stride * (h as isize - 1)) } else { p };
                        copy_mirrored(first, stride, w, h, &mut rgb);
                    }
                    let _ = buf.Unlock();
                }
            }
            failures = 0;
            if let Ok(mut s) = slot.lock() {
                *s = Some(Frame { w, h, rgb });
            }
            let _ = SetEvent(wake);
        }
    }
    Ok(())
}

/// Lê (`set` = None) ou muda a prioridade da exposição automática. Devolve o valor.
unsafe fn exposure_priority(ks: &IKsControl, set: Option<i32>) -> Option<i32> {
    let mut p = KSPROPERTY_CAMERACONTROL_S::default();
    p.Property.Anonymous.Anonymous.Set = PROPSETID_VIDCAP_CAMERACONTROL;
    p.Property.Anonymous.Anonymous.Id = KSPROPERTY_CAMERACONTROL_AUTO_EXPOSURE_PRIORITY.0 as u32;
    p.Property.Anonymous.Anonymous.Flags = if set.is_some() { KSPROPERTY_TYPE_SET } else { KSPROPERTY_TYPE_GET };
    if let Some(v) = set {
        p.Value = v;
        p.Flags = KSPROPERTY_CAMERACONTROL_FLAGS_MANUAL as u32;
    }
    let mut out = p;
    let size = std::mem::size_of::<KSPROPERTY_CAMERACONTROL_S>() as u32;
    let mut returned = 0u32;
    unsafe { ks.KsProperty(&p.Property, size, &mut out as *mut _ as *mut _, size, &mut returned).ok()? };
    Some(out.Value)
}

/// Devolve a prioridade da exposição original quando a captura termina.
struct RestorePriority(IKsControl, i32);

impl Drop for RestorePriority {
    fn drop(&mut self) {
        unsafe {
            exposure_priority(&self.0, Some(self.1));
        }
    }
}

/// BGRX (Windows) -> RGB, espelhando na horizontal.
unsafe fn copy_mirrored(first_row: *const u8, pitch: isize, w: usize, h: usize, out: &mut [u8]) {
    for y in 0..h {
        let row = unsafe { std::slice::from_raw_parts(first_row.offset(pitch * y as isize), w * 4) };
        let dst = &mut out[y * w * 3..(y + 1) * w * 3];
        for x in 0..w {
            let s = &row[(w - 1 - x) * 4..(w - 1 - x) * 4 + 3];
            let d = &mut dst[x * 3..x * 3 + 3];
            d[0] = s[2];
            d[1] = s[1];
            d[2] = s[0];
        }
    }
}
