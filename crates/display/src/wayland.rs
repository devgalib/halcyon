//! A private, minimal Wayland server with exactly one kind of client: crosvm's virtual display.
use crate::{DmabufFrame, Frame, Latest, Pixels, Release, ShmFrame};
use rustix::event::{PollFd, PollFlags, poll};
use rustix::mm::{MapFlags, ProtFlags, mmap, munmap};
use std::io;
use std::os::fd::{AsFd, OwnedFd};
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use wayland_protocols::wp::linux_dmabuf::zv1::server::{
    zwp_linux_buffer_params_v1::{self, ZwpLinuxBufferParamsV1},
    zwp_linux_dmabuf_v1::{self, ZwpLinuxDmabufV1},
};
use wayland_protocols::wp::viewporter::server::{
    wp_viewport::{self, WpViewport},
    wp_viewporter::{self, WpViewporter},
};
use wayland_protocols::xdg::shell::server::{
    xdg_surface::{self, XdgSurface},
    xdg_toplevel::{self, XdgToplevel},
    xdg_wm_base::{self, XdgWmBase},
};
use wayland_server::backend::{ClientData, ClientId, DisconnectReason};
use wayland_server::protocol::{
    wl_buffer::{self, WlBuffer},
    wl_callback::{self, WlCallback},
    wl_compositor::{self, WlCompositor},
    wl_region::{self, WlRegion},
    wl_seat::{self, WlSeat},
    wl_shm::{self, WlShm},
    wl_shm_pool::{self, WlShmPool},
    wl_subcompositor::{self, WlSubcompositor},
    wl_subsurface::{self, WlSubsurface},
    wl_surface::{self, WlSurface},
};
use wayland_server::{
    Client, DataInit, Dispatch, Display, DisplayHandle, GlobalDispatch, ListeningSocket, New,
    Resource,
};

/// Read-only mapping of a client shared memory pool.
pub struct Pool {
    ptr: *mut std::ffi::c_void,
    len: usize,
}

// SAFETY: the mapping is read-only here, never remapped, and unmapped only on drop.
unsafe impl Send for Pool {}
unsafe impl Sync for Pool {}

impl Pool {
    fn map(fd: &OwnedFd, len: usize) -> io::Result<Self> {
        if len == 0 || rustix::fs::fstat(fd)?.st_size < len as i64 {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        // SAFETY: a fresh mapping at a kernel-chosen address, inside the file as checked above.
        let ptr = unsafe {
            mmap(
                std::ptr::null_mut(),
                len,
                ProtFlags::READ,
                MapFlags::SHARED,
                fd,
                0,
            )
        }?;
        Ok(Self { ptr, len })
    }

    /// Pixel bytes. The guest may still be drawing, so torn content is possible, never invalid memory.
    pub fn bytes(&self, offset: usize, len: usize) -> Option<&[u8]> {
        let end = offset.checked_add(len)?;
        // SAFETY: the range is inside the mapping, which lives as long as `self`.
        (end <= self.len)
            .then(|| unsafe { std::slice::from_raw_parts(self.ptr.cast::<u8>().add(offset), len) })
    }
}

impl Drop for Pool {
    fn drop(&mut self) {
        // SAFETY: `ptr` and `len` come from the matching `mmap`.
        let _ = unsafe { munmap(self.ptr, self.len) };
    }
}

pub struct PoolData {
    fd: OwnedFd,
    map: Mutex<Option<Arc<Pool>>>,
}

pub enum BufferData {
    Shm {
        pool: Arc<Pool>,
        offset: usize,
        width: u32,
        height: u32,
        stride: usize,
        fourcc: u32,
    },
    Dmabuf {
        fd: Arc<OwnedFd>,
        offset: u32,
        width: u32,
        height: u32,
        stride: u32,
        fourcc: u32,
        modifier: u64,
    },
    Invalid,
}

struct Plane {
    fd: OwnedFd,
    offset: u32,
    stride: u32,
    modifier: u64,
}

#[derive(Default)]
struct Pending {
    buffer: Option<Option<WlBuffer>>,
    callbacks: Vec<WlCallback>,
}

type SurfaceData = Mutex<Pending>;

pub struct ParamsData(Mutex<Option<Plane>>);

struct State {
    latest: Arc<Latest>,
    serial: Arc<AtomicU64>,
    configure: u32,
    on_frame: Box<dyn Fn() + Send>,
    /// (fourcc, modifier) pairs the UI's GPU can import.
    formats: Vec<(u32, u64)>,
    started: std::time::Instant,
}

struct NoData;
impl ClientData for NoData {
    fn initialized(&self, _: ClientId) {}
    fn disconnected(&self, _: ClientId, _: DisconnectReason) {}
}

/// Running display server; dropping it stops the thread.
pub struct Server {
    stop: Arc<AtomicBool>,
    thread: Option<std::thread::JoinHandle<()>>,
    pub latest: Arc<Latest>,
}

impl Server {
    /// Listens on `path`. `on_frame` runs on the server thread for every new frame and must not block.
    pub fn start(
        path: &Path,
        formats: Vec<(u32, u64)>,
        on_frame: impl Fn() + Send + 'static,
    ) -> io::Result<Self> {
        let mut display: Display<State> = Display::new().map_err(io::Error::other)?;
        let dh = display.handle();
        dh.create_global::<State, WlCompositor, _>(4, ());
        dh.create_global::<State, WlSubcompositor, _>(1, ());
        dh.create_global::<State, WlShm, _>(1, ());
        dh.create_global::<State, WlSeat, _>(5, ());
        dh.create_global::<State, WpViewporter, _>(1, ());
        dh.create_global::<State, XdgWmBase, _>(1, ());
        if !formats.is_empty() {
            dh.create_global::<State, ZwpLinuxDmabufV1, _>(3, ());
        }
        // After a quick restart, the previous window may still be closing.
        let end = Instant::now() + Duration::from_secs(5);
        let socket = loop {
            match ListeningSocket::bind_absolute(path.to_owned()) {
                Ok(s) => break s,
                Err(e) if Instant::now() > end => return Err(io::Error::other(e)),
                Err(_) => std::thread::sleep(Duration::from_millis(50)),
            }
        };
        let latest = Arc::new(Latest::default());
        let stop = Arc::new(AtomicBool::new(false));
        let mut state = State {
            latest: latest.clone(),
            serial: Arc::default(),
            configure: 0,
            on_frame: Box::new(on_frame),
            formats,
            started: std::time::Instant::now(),
        };
        let stopped = stop.clone();
        let thread = std::thread::Builder::new()
            .name("guest-display".into())
            .spawn(move || {
                while !stopped.load(Ordering::Relaxed) {
                    let backend_fd = display.as_fd();
                    let mut fds = [
                        PollFd::new(&socket, PollFlags::IN),
                        PollFd::new(&backend_fd, PollFlags::IN),
                    ];
                    let wait = rustix::time::Timespec {
                        tv_sec: 0,
                        tv_nsec: 200_000_000,
                    };
                    let _ = poll(&mut fds, Some(&wait));
                    if let Ok(Some(stream)) = socket.accept() {
                        let _ = display.handle().insert_client(stream, Arc::new(NoData));
                    }
                    if display.dispatch_clients(&mut state).is_err() {
                        break;
                    }
                    let _ = display.flush_clients();
                }
                state.latest.set(None);
            })?;
        Ok(Self {
            stop,
            thread: Some(thread),
            latest,
        })
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

impl State {
    fn commit(&mut self, surface: &WlSurface, data: &SurfaceData) {
        let (buffer, callbacks) = {
            let mut p = data.lock().unwrap_or_else(|e| e.into_inner());
            (p.buffer.take(), std::mem::take(&mut p.callbacks))
        };
        let _ = surface;
        match buffer {
            Some(Some(buf)) => {
                let Some((width, height, fourcc, pixels)) =
                    buf.data::<BufferData>().and_then(BufferData::pixels)
                else {
                    buf.release();
                    return;
                };
                let serial = self.serial.fetch_add(1, Ordering::Relaxed);
                self.latest.set(Some(Arc::new(Frame {
                    width,
                    height,
                    fourcc,
                    serial,
                    pixels,
                    _release: Release(Some(Box::new(move || buf.release()))),
                })));
                (self.on_frame)();
            }
            Some(None) => self.latest.set(None),
            None => {}
        }
        let now = self.started.elapsed().as_millis() as u32;
        for cb in callbacks {
            cb.done(now);
        }
    }
}

impl BufferData {
    fn pixels(&self) -> Option<(u32, u32, u32, Pixels)> {
        match self {
            Self::Shm {
                pool,
                offset,
                width,
                height,
                stride,
                fourcc,
            } => Some((
                *width,
                *height,
                *fourcc,
                Pixels::Shm(ShmFrame {
                    pool: pool.clone(),
                    offset: *offset,
                    stride: *stride,
                }),
            )),
            Self::Dmabuf {
                fd,
                offset,
                width,
                height,
                stride,
                fourcc,
                modifier,
            } => Some((
                *width,
                *height,
                *fourcc,
                Pixels::Dmabuf(DmabufFrame {
                    fd: fd.clone(),
                    offset: *offset,
                    stride: *stride,
                    modifier: *modifier,
                }),
            )),
            Self::Invalid => None,
        }
    }
}

macro_rules! global {
    ($iface:ty, |$res:ident, $state:ident| $body:expr) => {
        impl GlobalDispatch<$iface, ()> for State {
            fn bind(
                $state: &mut Self,
                _: &DisplayHandle,
                _: &Client,
                new: New<$iface>,
                _: &(),
                init: &mut DataInit<'_, Self>,
            ) {
                let $res = init.init(new, ());
                $body
            }
        }
    };
}

global!(WlCompositor, |_r, _s| ());
global!(WlSubcompositor, |_r, _s| ());
global!(WpViewporter, |_r, _s| ());
global!(XdgWmBase, |_r, _s| ());
global!(WlSeat, |r, _s| r.capabilities(wl_seat::Capability::empty()));
global!(WlShm, |r, _s| {
    r.format(wl_shm::Format::Argb8888);
    r.format(wl_shm::Format::Xrgb8888);
});
global!(
    ZwpLinuxDmabufV1,
    |r, s| for (format, modifier) in &s.formats {
        r.format(*format);
        if r.version() >= 3 {
            r.modifier(*format, (*modifier >> 32) as u32, *modifier as u32);
        }
    }
);

macro_rules! dispatch {
    ($iface:ty, $data:ty, |$state:ident, $res:ident, $req:ident, $d:ident, $init:ident| $body:expr) => {
        impl Dispatch<$iface, $data> for State {
            fn request(
                $state: &mut Self,
                _: &Client,
                $res: &$iface,
                $req: <$iface as Resource>::Request,
                $d: &$data,
                _: &DisplayHandle,
                $init: &mut DataInit<'_, Self>,
            ) {
                $body
            }
        }
    };
}

dispatch!(WlCompositor, (), |_s, _r, req, _d, init| match req {
    wl_compositor::Request::CreateSurface { id } => {
        init.init(id, SurfaceData::default());
    }
    wl_compositor::Request::CreateRegion { id } => {
        init.init(id, ());
    }
    _ => {}
});
dispatch!(WlSubcompositor, (), |_s, _r, req, _d, init| {
    if let wl_subcompositor::Request::GetSubsurface { id, .. } = req {
        init.init(id, ());
    }
});
dispatch!(WpViewporter, (), |_s, _r, req, _d, init| {
    if let wp_viewporter::Request::GetViewport { id, .. } = req {
        init.init(id, ());
    }
});
dispatch!(WlSubsurface, (), |_s, _r, _req, _d, _i| {
    let _: wl_subsurface::Request = _req;
});
dispatch!(WpViewport, (), |_s, _r, _req, _d, _i| {
    let _: wp_viewport::Request = _req;
});
dispatch!(WlRegion, (), |_s, _r, _req, _d, _i| {
    let _: wl_region::Request = _req;
});
dispatch!(WlCallback, (), |_s, _r, _req, _d, _i| {
    let _: wl_callback::Request = _req;
});
dispatch!(XdgToplevel, (), |_s, _r, _req, _d, _i| {
    let _: xdg_toplevel::Request = _req;
});
dispatch!(WlBuffer, BufferData, |_s, _r, _req, _d, _i| {
    let _: wl_buffer::Request = _req;
});
dispatch!(WlSeat, (), |_s, r, req, _d, _i| match req {
    wl_seat::Request::Release => {}
    _ => r.post_error(
        wl_seat::Error::MissingCapability,
        "the virtual seat has no devices"
    ),
});
dispatch!(XdgWmBase, (), |_s, _r, req, _d, init| match req {
    xdg_wm_base::Request::GetXdgSurface { id, .. } => {
        init.init(id, ());
    }
    xdg_wm_base::Request::CreatePositioner { id } => {
        // Popups are never used by a virtual display; satisfy the protocol only.
        init.init(id, ());
    }
    _ => {}
});
dispatch!(
    wayland_protocols::xdg::shell::server::xdg_positioner::XdgPositioner,
    (),
    |_s, _r, _req, _d, _i| ()
);
dispatch!(XdgSurface, (), |s, r, req, _d, init| {
    if let xdg_surface::Request::GetToplevel { id } = req {
        let top = init.init(id, ());
        top.configure(0, 0, Vec::new());
        s.configure += 1;
        r.configure(s.configure);
    }
});
dispatch!(WlSurface, SurfaceData, |s, r, req, d, init| {
    match req {
        wl_surface::Request::Attach { buffer, .. } => {
            let old = d
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .buffer
                .replace(buffer);
            if let Some(Some(b)) = old {
                b.release();
            }
        }
        wl_surface::Request::Frame { callback } => {
            let cb = init.init(callback, ());
            d.lock()
                .unwrap_or_else(|e| e.into_inner())
                .callbacks
                .push(cb);
        }
        wl_surface::Request::Commit => s.commit(r, d),
        _ => {}
    }
});
dispatch!(WlShm, (), |_s, r, req, _d, init| {
    if let wl_shm::Request::CreatePool { id, fd, size } = req {
        let map = usize::try_from(size)
            .ok()
            .and_then(|n| Pool::map(&fd, n).ok());
        if map.is_none() {
            r.post_error(wl_shm::Error::InvalidFd, "the pool cannot be mapped");
        }
        init.init(
            id,
            PoolData {
                fd,
                map: Mutex::new(map.map(Arc::new)),
            },
        );
    }
});
dispatch!(WlShmPool, PoolData, |_s, r, req, d, init| match req {
    wl_shm_pool::Request::CreateBuffer {
        id,
        offset,
        width,
        height,
        stride,
        format,
    } => {
        let pool = d.map.lock().unwrap_or_else(|e| e.into_inner()).clone();
        let fourcc = match format.into_result() {
            // Android writes red first into a screen it declares blue-first, and crosvm repeats the claim.
            Ok(wl_shm::Format::Argb8888) => Some(FOURCC_AB24),
            Ok(wl_shm::Format::Xrgb8888) => Some(FOURCC_XB24),
            Ok(f) => Some(f as u32),
            Err(_) => None,
        };
        let valid = offset >= 0
            && width > 0
            && height > 0
            && i64::from(stride) >= i64::from(width) * 4
            && pool
                .as_ref()
                .is_some_and(|p| offset as u64 + stride as u64 * height as u64 <= p.len as u64);
        let data = match (pool, fourcc, valid) {
            (Some(pool), Some(fourcc), true) => BufferData::Shm {
                pool,
                offset: offset as usize,
                width: width as u32,
                height: height as u32,
                stride: stride as usize,
                fourcc,
            },
            _ => {
                r.post_error(wl_shm::Error::InvalidStride, "invalid buffer geometry");
                BufferData::Invalid
            }
        };
        init.init(id, data);
    }
    wl_shm_pool::Request::Resize { size } => {
        if let Some(new) = usize::try_from(size)
            .ok()
            .and_then(|n| Pool::map(&d.fd, n).ok())
        {
            *d.map.lock().unwrap_or_else(|e| e.into_inner()) = Some(Arc::new(new));
        }
    }
    _ => {}
});
dispatch!(ZwpLinuxDmabufV1, (), |_s, _r, req, _d, init| {
    if let zwp_linux_dmabuf_v1::Request::CreateParams { params_id } = req {
        init.init(params_id, ParamsData(Mutex::new(None)));
    }
});

fn dmabuf(d: &ParamsData, width: i32, height: i32, fourcc: u32) -> BufferData {
    let plane = d.0.lock().unwrap_or_else(|e| e.into_inner()).take();
    match plane {
        Some(p) if width > 0 && height > 0 => BufferData::Dmabuf {
            fd: Arc::new(p.fd),
            offset: p.offset,
            width: width as u32,
            height: height as u32,
            stride: p.stride,
            fourcc,
            modifier: p.modifier,
        },
        _ => BufferData::Invalid,
    }
}

impl Dispatch<ZwpLinuxBufferParamsV1, ParamsData> for State {
    fn request(
        _: &mut Self,
        client: &Client,
        res: &ZwpLinuxBufferParamsV1,
        req: zwp_linux_buffer_params_v1::Request,
        d: &ParamsData,
        dh: &DisplayHandle,
        init: &mut DataInit<'_, Self>,
    ) {
        use zwp_linux_buffer_params_v1::Request;
        match req {
            Request::Add {
                fd,
                plane_idx: 0,
                offset,
                stride,
                modifier_hi,
                modifier_lo,
            } => {
                *d.0.lock().unwrap_or_else(|e| e.into_inner()) = Some(Plane {
                    fd,
                    offset,
                    stride,
                    modifier: u64::from(modifier_hi) << 32 | u64::from(modifier_lo),
                });
            }
            Request::Create {
                width,
                height,
                format,
                ..
            } => {
                match client.create_resource::<WlBuffer, BufferData, Self>(
                    dh,
                    1,
                    dmabuf(d, width, height, format),
                ) {
                    Ok(b) => res.created(&b),
                    Err(_) => res.failed(),
                }
            }
            Request::CreateImmed {
                buffer_id,
                width,
                height,
                format,
                ..
            } => {
                init.init(buffer_id, dmabuf(d, width, height, format));
            }
            _ => {}
        }
    }
}

const fn fourcc(c: &[u8; 4]) -> u32 {
    u32::from_le_bytes(*c)
}
pub const FOURCC_AR24: u32 = fourcc(b"AR24");
pub const FOURCC_XR24: u32 = fourcc(b"XR24");
pub const FOURCC_AB24: u32 = fourcc(b"AB24");
pub const FOURCC_XB24: u32 = fourcc(b"XB24");
