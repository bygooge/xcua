//! Screenshot capture with a black-image fallback chain.
//!
//! Why the chain matters: `PrintWindow(PW_RENDERFULLCONTENT)` renders a window's
//! own content even when it is covered, but Electron, Qt and other self-drawn
//! windows frequently return an all-black bitmap instead. Handing that black
//! bitmap to OCR produces zero words and looks like "the window is empty", so a
//! black result is detected and the capture retried another way.
//!
//! Chain (what `--capture auto` walks):
//! 1. `printwindow` — works for ordinary windows and covered ones.
//! 2. `screen_fallback` — activate the window, wait, then read the screen
//!    pixels over its visible rectangle.
//!
//! `--capture printwindow|screen` forces one step, which is what the
//! comparison testing in the README needs.

use crate::native;
use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::Graphics::Gdi::{
    BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, DeleteDC, DeleteObject, GetDC,
    GetDIBits, ReleaseDC, SelectObject, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS,
    HGDIOBJ, SRCCOPY, CAPTUREBLT,
};

/// PW_RENDERFULLCONTENT: also render DirectComposition/DirectX content.
const PW_RENDERFULLCONTENT: u32 = 0x0000_0002;

/// A capture is "black" when this share of sampled pixels is near-black.
///
/// A legitimately all-black window is rare, and the cost of a wrong verdict is a
/// wasted fallback, so the threshold is deliberately high.
const BLACK_PIXEL_RATIO: f64 = 0.98;
/// Luminance at or below this counts as near-black (0-255 scale).
const BLACK_LUMINANCE: u32 = 12;

/// One captured image in RGBA8.
pub struct Image {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

impl Image {
    /// Share of sampled pixels that are near-black, 0.0-1.0.
    ///
    /// Sampling is uniform rather than exhaustive: a 4K frame is 8 million
    /// pixels and the verdict does not need every one of them.
    pub fn black_ratio(&self) -> f64 {
        let total = (self.width as usize) * (self.height as usize);
        if total == 0 {
            return 0.0;
        }
        // Sample at most ~64k pixels, evenly spread over the frame.
        let step = (total / 65_536).max(1);
        let mut dark = 0usize;
        let mut seen = 0usize;
        let mut i = 0usize;
        while i < total {
            let o = i * 4;
            let r = self.rgba[o] as u32;
            let g = self.rgba[o + 1] as u32;
            let b = self.rgba[o + 2] as u32;
            // Rec. 601 luma, integer approximation.
            let luma = (r * 299 + g * 587 + b * 114) / 1000;
            if luma <= BLACK_LUMINANCE {
                dark += 1;
            }
            seen += 1;
            i += step;
        }
        if seen == 0 {
            return 0.0;
        }
        dark as f64 / seen as f64
    }

    pub fn is_black(&self) -> bool {
        self.black_ratio() >= BLACK_PIXEL_RATIO
    }

    /// Encode as PNG. Uses the `png` crate so the output is normally compressed
    /// rather than a multi-megabyte stored stream.
    pub fn to_png(&self) -> Result<Vec<u8>, String> {
        let mut out = Vec::new();
        {
            let mut encoder = png::Encoder::new(&mut out, self.width, self.height);
            encoder.set_color(png::ColorType::Rgba);
            encoder.set_depth(png::BitDepth::Eight);
            let mut writer = encoder
                .write_header()
                .map_err(|e| format!("png header: {e}"))?;
            writer
                .write_image_data(&self.rgba)
                .map_err(|e| format!("png data: {e}"))?;
        }
        Ok(out)
    }
}

/// Capture one window's own content through PrintWindow.
pub fn capture_printwindow(hwnd: HWND) -> Result<Image, String> {
    let rect = native::window_rect(hwnd).ok_or("GetWindowRect failed; window may be gone")?;
    let w = rect.right - rect.left;
    let h = rect.bottom - rect.top;
    if w <= 0 || h <= 0 {
        return Err(format!("window has an empty rect ({w}x{h})"));
    }
    capture_with(hwnd, w, h, true)
}

/// Capture the screen pixels under an explicit rectangle.
pub fn capture_screen(x: i32, y: i32, w: i32, h: i32) -> Result<Image, String> {
    if w <= 0 || h <= 0 {
        return Err(format!("empty rect ({w}x{h})"));
    }
    capture_at(x, y, w, h)
}

/// Capture the screen area a window occupies, after bringing it forward.
///
/// Used as the last step of the fallback chain: an occluded or self-drawn window
/// that PrintWindow cannot render still has visible pixels on screen once it is
/// in front.
pub fn capture_window_from_screen(hwnd: HWND) -> Result<Image, String> {
    let rect = native::window_rect(hwnd).ok_or("GetWindowRect failed")?;
    // Prefer the DWM extended frame: it excludes the invisible resize border
    // that GetWindowRect includes on modern Windows.
    let rect = native::extended_frame_bounds(hwnd).unwrap_or(rect);
    let w = rect.right - rect.left;
    let h = rect.bottom - rect.top;
    if w <= 0 || h <= 0 {
        return Err(format!("window has an empty rect ({w}x{h})"));
    }
    let _ = native::set_foreground(hwnd);
    std::thread::sleep(std::time::Duration::from_millis(180));
    capture_at(rect.left, rect.top, w, h)
}

fn capture_with(hwnd: HWND, w: i32, h: i32, print: bool) -> Result<Image, String> {
    unsafe {
        let screen_dc = GetDC(HWND::default());
        if screen_dc.0.is_null() {
            return Err("GetDC failed".into());
        }
        let mem_dc = CreateCompatibleDC(screen_dc);
        if mem_dc.0.is_null() {
            ReleaseDC(HWND::default(), screen_dc);
            return Err("CreateCompatibleDC failed".into());
        }
        let bmp = CreateCompatibleBitmap(screen_dc, w, h);
        if bmp.0.is_null() {
            DeleteDC(mem_dc);
            ReleaseDC(HWND::default(), screen_dc);
            return Err("CreateCompatibleBitmap failed".into());
        }
        let old = SelectObject(mem_dc, windows::Win32::Graphics::Gdi::HGDIOBJ(bmp.0));
        let printed = if print {
            native::print_window(hwnd, mem_dc, PW_RENDERFULLCONTENT)
        } else {
            false
        };
        if !printed {
            // BitBlt the screen area the window covers.
            BitBlt(
                mem_dc,
                0,
                0,
                w,
                h,
                screen_dc,
                native::window_rect(hwnd).map(|r| r.left).unwrap_or(0),
                native::window_rect(hwnd).map(|r| r.top).unwrap_or(0),
                SRCCOPY | CAPTUREBLT,
            );
        }
        let img = read_dib(mem_dc, bmp, w, h);
        SelectObject(mem_dc, old);
        DeleteObject(HGDIOBJ(bmp.0));
        DeleteDC(mem_dc);
        ReleaseDC(HWND::default(), screen_dc);
        img
    }
}

fn capture_at(x: i32, y: i32, w: i32, h: i32) -> Result<Image, String> {
    unsafe {
        let screen_dc = GetDC(HWND::default());
        if screen_dc.0.is_null() {
            return Err("GetDC failed".into());
        }
        let mem_dc = CreateCompatibleDC(screen_dc);
        let bmp = CreateCompatibleBitmap(screen_dc, w, h);
        if mem_dc.0.is_null() || bmp.0.is_null() {
            if !mem_dc.0.is_null() {
                DeleteDC(mem_dc);
            }
            if !bmp.0.is_null() {
                DeleteObject(HGDIOBJ(bmp.0));
            }
            ReleaseDC(HWND::default(), screen_dc);
            return Err("GDI object creation failed".into());
        }
        let old = SelectObject(mem_dc, HGDIOBJ(bmp.0));
        BitBlt(mem_dc, 0, 0, w, h, screen_dc, x, y, SRCCOPY | CAPTUREBLT);
        let img = read_dib(mem_dc, bmp, w, h);
        SelectObject(mem_dc, old);
        DeleteObject(HGDIOBJ(bmp.0));
        DeleteDC(mem_dc);
        ReleaseDC(HWND::default(), screen_dc);
        img
    }
}

/// Read a DIB section out of a bitmap as RGBA8.
unsafe fn read_dib(
    dc: windows::Win32::Graphics::Gdi::HDC,
    bmp: windows::Win32::Graphics::Gdi::HBITMAP,
    w: i32,
    h: i32,
) -> Result<Image, String> {
    let mut info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: w,
            // Negative height asks for top-down rows, so no flip is needed.
            biHeight: -h,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            biSizeImage: 0,
            biXPelsPerMeter: 0,
            biYPelsPerMeter: 0,
            biClrUsed: 0,
            biClrImportant: 0,
        },
        bmiColors: [windows::Win32::Graphics::Gdi::RGBQUAD::default()],
    };
    let len = (w as usize) * (h as usize) * 4;
    let mut buf = vec![0u8; len];
    let got = GetDIBits(
        dc,
        bmp,
        0,
        h as u32,
        Some(buf.as_mut_ptr() as *mut _),
        &mut info as *mut BITMAPINFO,
        DIB_RGB_COLORS,
    );
    if got == 0 {
        return Err("GetDIBits returned 0".into());
    }
    // GDI gives BGRA; the rest of the pipeline wants RGBA.
    for px in buf.chunks_exact_mut(4) {
        px.swap(0, 2);
    }
    Ok(Image {
        width: w as u32,
        height: h as u32,
        rgba: buf,
    })
}

/// One step of the capture chain, with the method name that produced it.
pub struct Capture {
    pub image: Image,
    pub method: &'static str,
}

// ---------------------------------------------------------------- WGC

/// `IGraphicsCaptureItemInterop`, which the `windows` crate does not project.
///
/// This is the only way to build a `GraphicsCaptureItem` from a plain HWND: the
/// projected `TryCreateFromWindowId` needs a WinRT `WindowId`, and there is no
/// HWND-to-WindowId factory in this projection.
///
/// IID {3628E81B-3CAC-4C66-8A90-1918D1C7D3F8}
const IID_GRAPHICS_CAPTURE_ITEM_INTEROP: windows::core::GUID =
    windows::core::GUID::from_u128(0x3628E81B_3CAC_4C60_B7F4_23CE0E0C3356);

/// The vtable layout of `IGraphicsCaptureItemInterop`.
///
/// `CreateForWindow` takes a `REFIID` as well as the HWND, because the caller
/// decides which interface the item is returned as — `IInspectable` here.
#[repr(C)]
pub struct CaptureItemInteropVtbl {
    query_interface: unsafe extern "system" fn(
        *mut core::ffi::c_void,
        *const windows::core::GUID,
        *mut *mut core::ffi::c_void,
    ) -> windows::core::HRESULT,
    add_ref: unsafe extern "system" fn(*mut core::ffi::c_void) -> u32,
    release: unsafe extern "system" fn(*mut core::ffi::c_void) -> u32,
    create_for_window: unsafe extern "system" fn(
        *mut core::ffi::c_void,
        HWND,
        *const windows::core::GUID,
        *mut *mut core::ffi::c_void,
    ) -> windows::core::HRESULT,
    create_for_monitor: unsafe extern "system" fn(
        *mut core::ffi::c_void,
        *mut core::ffi::c_void,
        *const windows::core::GUID,
        *mut *mut core::ffi::c_void,
    ) -> windows::core::HRESULT,
    create_for_window_id: unsafe extern "system" fn(
        *mut core::ffi::c_void,
        u64,
        *const windows::core::GUID,
        *mut *mut core::ffi::c_void,
    ) -> windows::core::HRESULT,
}

/// IID of `IGraphicsCaptureItem` — the REFIID `CreateForWindow` must be given.
///
/// `CreateForWindow` returns whatever interface the caller names; naming
/// IInspectable here is what made the call fail with "interface not supported".
const IID_GRAPHICS_CAPTURE_ITEM: windows::core::GUID =
    windows::core::GUID::from_u128(0x79C3F95B_31F7_4EC2_A464_632EF5D30760);


/// `IGraphicsCaptureItemInterop` as a COM interface pointer.
///
/// The `Interface` impl is what makes `RoGetActivationFactory::<T>` request the
/// right IID; without it the factory hands back an IUnknown whose vtable has no
/// `CreateForWindow` at slot 3. The type is a bare pointer, which is what
/// `transmute_copy` in the default `from_raw`/`as_raw` expects.
#[repr(transparent)]
#[derive(Clone)]
pub struct CaptureItemInterop(*mut core::ffi::c_void);

unsafe impl windows::core::Interface for CaptureItemInterop {
    type Vtable = CaptureItemInteropVtbl;
    const IID: windows::core::GUID = IID_GRAPHICS_CAPTURE_ITEM_INTEROP;
}

/// Capture one window through Windows Graphics Capture.
///
/// WGC is the backend for Electron/Qt/self-drawn windows where PrintWindow
/// returns a black bitmap. It captures the window's own composition surface, so
/// it works while the window is occluded — but it needs a Direct3D11 device, and
/// the returned frame is BGRA on a software texture.
pub fn capture_wgc(hwnd: HWND) -> Result<Image, String> {
    use windows::core::Interface;
    use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_MULTITHREADED};

    // `RoGetActivationFactory` and every WinRT call need an apartment.
    let init = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
    let we_own = init.is_ok();
    let result = capture_wgc_inner(hwnd);
    if we_own {
        unsafe { CoUninitialize() };
    }
    result
}

fn capture_wgc_inner(hwnd: HWND) -> Result<Image, String> {
    use windows::core::Interface;

    // `IGraphicsCaptureItemInterop::CreateForWindow` throws a C++ exception
    // across the ABI for a window it refuses to capture (a dead HWND, the
    // desktop Progman window, a cloaked CoreWindow). With `panic = "abort"`
    // and no unwind tables that surfaces as an unexplained exit code 127, so
    // every refusal has to be turned into an error before the call is made.
    if !native::is_window(hwnd) {
        return Err(format!("window {} no longer exists", hwnd.0 as i64));
    }
    if !native::is_visible(hwnd) {
        return Err("window is not visible; Windows Graphics Capture needs a visible window".into());
    }
    if native::is_minimized(hwnd) {
        return Err("window is minimized; restore it before capturing".into());
    }
    if native::is_cloaked(hwnd) {
        return Err("window is cloaked; Windows Graphics Capture cannot see it".into());
    }
    if native::is_shell_or_desktop(hwnd) {
        return Err(
            "the shell/desktop window has no composition surface to capture; use --capture screen".into(),
        );
    }

    let item = wgc_item(hwnd)?;
    let size = item
        .Size()
        .map_err(|e| format!("GraphicsCaptureItem.Size failed: {e}"))?;
    let (w, h) = (size.Width, size.Height);
    if w <= 0 || h <= 0 {
        return Err(format!("capture item has an empty size ({w}x{h})"));
    }
    // Device and frame pool: a software D3D11 device is enough and avoids
    // depending on a discrete GPU being present.
    let device = create_d3d_device().map_err(|e| format!("D3D11 device: {e}"))?;
    let winrt = winrt_device(&device)?;
    let pool = windows::Graphics::Capture::Direct3D11CaptureFramePool::CreateFreeThreaded(
        &winrt,
        windows::Graphics::DirectX::DirectXPixelFormat(87), // B8G8R8A8UIntNormalized
        2,
        size,
    )
    .map_err(|e| format!("frame pool: {e}"))?;
    let session = pool
        .CreateCaptureSession(&item)
        .map_err(|e| format!("capture session: {e}"))?;
    session
        .StartCapture()
        .map_err(|e| format!("StartCapture: {e}"))?;
    // The first frame arrives asynchronously; give the compositor a moment.
    std::thread::sleep(std::time::Duration::from_millis(120));
    let frame = pool
        .TryGetNextFrame()
        .map_err(|e| format!("TryGetNextFrame: {e}"))?;
    let surface = frame
        .Surface()
        .map_err(|e| format!("frame surface: {e}"))?;
    let bytes = read_surface(&device, &surface)?;
    let _ = session.Close();
    let _ = pool.Close();
    // WGC frames are B8G8R8A8; the pipeline wants RGBA.
    let mut rgba = bytes;
    for px in rgba.chunks_exact_mut(4) {
        px.swap(0, 2);
    }
    Ok(Image {
        width: w as u32,
        height: h as u32,
        rgba,
    })
}

/// `GraphicsCaptureItem` for a window, via the unprojected interop interface.
///
/// `CreateForWindow` is the only way to bind a capture item to a plain HWND; the
/// projected `TryCreateFromWindowId` needs a WinRT `WindowId`, and there is no
/// HWND-to-WindowId factory in this projection.
fn wgc_item(hwnd: HWND) -> Result<windows::Graphics::Capture::GraphicsCaptureItem, String> {
    use windows::core::Interface;
    use windows::Win32::System::WinRT::RoGetActivationFactory;

    const RUNTIME_CLASS: &str = "Windows.Graphics.Capture.GraphicsCaptureItem";
    let class = windows::core::HSTRING::from(RUNTIME_CLASS);

    // 1. The activation factory, as a plain IInspectable.
    let base: windows::core::IInspectable = unsafe { RoGetActivationFactory(&class) }
        .map_err(|e| format!("RoGetActivationFactory({RUNTIME_CLASS}): {e}"))?;
    let base_raw = base.as_raw();

    // 2. QueryInterface for IGraphicsCaptureItemInterop, through IUnknown's vtable.
    let mut interop: *mut core::ffi::c_void = core::ptr::null_mut();
    let hr = unsafe {
        let iunknown_vtbl = *(base_raw as *const *const IUnknownVtbl);
        ((*iunknown_vtbl).query_interface)(
            base_raw,
            &IID_GRAPHICS_CAPTURE_ITEM_INTEROP,
            &mut interop,
        )
    };
    if hr.is_err() || interop.is_null() {
        return Err(format!("QueryInterface(IGraphicsCaptureItemInterop): {hr:?}"));
    }

    // 3. CreateForWindow(hwnd, IID_IGraphicsCaptureItem, &item)
    let mut item_raw: *mut core::ffi::c_void = core::ptr::null_mut();
    let hr = unsafe {
        let vtbl = *(interop as *const *const CaptureItemInteropVtbl);
        ((*vtbl).create_for_window)(
            interop,
            hwnd,
            &IID_GRAPHICS_CAPTURE_ITEM,
            &mut item_raw,
        )
    };

    // 4. Release the interop reference.
    unsafe {
        let vtbl = *(interop as *const *const CaptureItemInteropVtbl);
        ((*vtbl).release)(interop);
    }
    if hr.is_err() || item_raw.is_null() {
        return Err(format!("CreateForWindow failed: {hr:?}"));
    }
    // Safety: CreateForWindow handed us an owned GraphicsCaptureItem reference.
    let item = unsafe { windows::Graphics::Capture::GraphicsCaptureItem::from_raw(item_raw) };
    Ok(item)
}

/// The `IUnknown` vtable, needed to call `QueryInterface` manually.
#[repr(C)]
struct IUnknownVtbl {
    query_interface: unsafe extern "system" fn(
        *mut core::ffi::c_void,
        *const windows::core::GUID,
        *mut *mut core::ffi::c_void,
    ) -> windows::core::HRESULT,
    add_ref: unsafe extern "system" fn(*mut core::ffi::c_void) -> u32,
    release: unsafe extern "system" fn(*mut core::ffi::c_void) -> u32,
}

/// A software Direct3D11 device with BGRA support.
///
/// WARP keeps capture working on a machine with no usable GPU, and BGRA is the
/// format WGC delivers.
fn create_d3d_device() -> Result<windows::Win32::Graphics::Direct3D11::ID3D11Device, String> {
    use windows::Win32::Graphics::Direct3D::{D3D_DRIVER_TYPE_WARP, D3D_FEATURE_LEVEL_11_0};
    use windows::Win32::Graphics::Direct3D11::{
        D3D11CreateDevice, D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_SDK_VERSION, ID3D11Device,
    };
    let mut device: Option<ID3D11Device> = None;
    let mut level = windows::Win32::Graphics::Direct3D::D3D_FEATURE_LEVEL(0);
    unsafe {
        D3D11CreateDevice(
            None,
            D3D_DRIVER_TYPE_WARP,
            None,
            D3D11_CREATE_DEVICE_BGRA_SUPPORT,
            Some(&[D3D_FEATURE_LEVEL_11_0]),
            D3D11_SDK_VERSION,
            Some(&mut device as *mut Option<ID3D11Device>),
            Some(&mut level),
            None,
        )
    }
    .map_err(|e| format!("D3D11CreateDevice: {e}"))?;
    device.ok_or_else(|| "D3D11CreateDevice returned no device".to_string())
}

/// The WinRT `IDirect3DDevice` wrapper WGC's frame pool needs.
///
/// WGC takes a projected device, not a D3D11 one, and the only way to get there
/// is `CreateDirect3D11DeviceFromDXGIDevice` on the underlying DXGI device.
fn winrt_device(
    d3d: &windows::Win32::Graphics::Direct3D11::ID3D11Device,
) -> Result<windows::Graphics::DirectX::Direct3D11::IDirect3DDevice, String> {
    use windows::core::Interface;
    use windows::Win32::Graphics::Dxgi::IDXGIDevice;
    use windows::Win32::System::WinRT::Direct3D11::CreateDirect3D11DeviceFromDXGIDevice;
    let dxgi: IDXGIDevice = unsafe { d3d.cast() }.map_err(|e| format!("cast IDXGIDevice: {e}"))?;
    let inspectable = unsafe { CreateDirect3D11DeviceFromDXGIDevice(&dxgi) }
        .map_err(|e| format!("CreateDirect3D11DeviceFromDXGIDevice: {e}"))?;
    unsafe { inspectable.cast::<windows::Graphics::DirectX::Direct3D11::IDirect3DDevice>() }
        .map_err(|e| format!("cast IDirect3DDevice: {e}"))
}

/// Read a WGC frame surface into BGRA bytes.
///
/// The surface is a GPU texture, so it is copied into a CPU-readable staging
/// texture and mapped; without that copy the bytes are not addressable.
fn read_surface(
    device: &windows::Win32::Graphics::Direct3D11::ID3D11Device,
    surface: &windows::Graphics::DirectX::Direct3D11::IDirect3DSurface,
) -> Result<Vec<u8>, String> {
    use windows::core::Interface;
    use windows::Win32::Graphics::Direct3D11::{
        D3D11_MAP_READ, D3D11_MAPPED_SUBRESOURCE, D3D11_TEXTURE2D_DESC, D3D11_USAGE_STAGING,
        ID3D11Texture2D,
    };
    use windows::Win32::Graphics::Dxgi::Common::DXGI_SAMPLE_DESC;
    use windows::Win32::System::WinRT::Direct3D11::IDirect3DDxgiInterfaceAccess;

    let access: IDirect3DDxgiInterfaceAccess = unsafe { surface.cast() }
        .map_err(|e| format!("cast IDirect3DDxgiInterfaceAccess: {e}"))?;
    let src: ID3D11Texture2D = unsafe { access.GetInterface() }
        .map_err(|e| format!("GetInterface(ID3D11Texture2D): {e}"))?;

    let mut desc = D3D11_TEXTURE2D_DESC::default();
    unsafe { src.GetDesc(&mut desc) };
    let staging_desc = D3D11_TEXTURE2D_DESC {
        Width: desc.Width,
        Height: desc.Height,
        MipLevels: 1,
        ArraySize: 1,
        Format: desc.Format,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Usage: D3D11_USAGE_STAGING,
        BindFlags: 0,
        CPUAccessFlags: windows::Win32::Graphics::Direct3D11::D3D11_CPU_ACCESS_READ.0 as u32,
        MiscFlags: 0,
    };
    let mut staging: Option<ID3D11Texture2D> = None;
    unsafe {
        device
            .CreateTexture2D(&staging_desc, None, Some(&mut staging))
            .map_err(|e| format!("CreateTexture2D(staging): {e}"))?;
    }
    let staging = staging.ok_or("staging texture creation returned nothing")?;

    let context = unsafe { device.GetImmediateContext() }
        .map_err(|e| format!("GetImmediateContext: {e}"))?;
    unsafe {
        context.CopyResource(&staging, &src);
        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        context
            .Map(&staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))
            .map_err(|e| format!("Map: {e}"))?;
        let row = (desc.Width * 4) as usize;
        let mut out = vec![0u8; row * desc.Height as usize];
        for y in 0..desc.Height as usize {
            let src_row = (mapped.pData as *const u8).add(y * mapped.RowPitch as usize);
            let dst_row = out.as_mut_ptr().add(y * row);
            core::ptr::copy_nonoverlapping(src_row, dst_row, row);
        }
        context.Unmap(&staging, 0);
        Ok(out)
    }
}

/// Capture with the automatic fallback chain.
///
/// `--capture` selects the behaviour: `auto` walks the chain, the other values
/// force one step so the comparison report can be produced.
/// The accepted `--capture` values. Anything else used to fall through to the
/// auto chain silently, which made a typo look like a working screenshot.
pub fn is_valid_capture_mode(mode: &str) -> bool {
    matches!(mode.to_ascii_lowercase().as_str(), "auto" | "printwindow" | "wgc" | "screen")
}

pub fn capture_auto(hwnd: HWND, mode: &str) -> Result<Capture, String> {
    let mode = mode.to_ascii_lowercase();
    if !is_valid_capture_mode(&mode) {
        return Err(format!(
            "--capture must be auto|printwindow|wgc|screen, got '{mode}'"
        ));
    }
    let mode = mode.as_str();
    match mode {
        "printwindow" => Ok(Capture {
            image: capture_printwindow(hwnd)?,
            method: "printwindow",
        }),
        "wgc" => Ok(Capture {
            image: capture_wgc(hwnd)?,
            method: "wgc",
        }),
        "screen" => Ok(Capture {
            image: capture_window_from_screen(hwnd)?,
            method: "screen_fallback",
        }),
        _ => {
            // 1. PrintWindow, unless it fails or comes back black.
            match capture_printwindow(hwnd) {
                Ok(img) if !img.is_black() => Ok(Capture {
                    image: img,
                    method: "printwindow",
                }),
                other => {
                    // 2. WGC for self-drawn windows PrintWindow renders black.
                    if let Ok(img) = capture_wgc(hwnd) {
                        if !img.is_black() {
                            return Ok(Capture {
                                image: img,
                                method: "wgc",
                            });
                        }
                    }
                    // 3. Screen fallback over the visible rectangle.
                    match capture_window_from_screen(hwnd) {
                        Ok(img) => Ok(Capture {
                            image: img,
                            method: "screen_fallback",
                        }),
                        Err(e) => match other {
                            Err(first) => Err(format!("{first}; screen fallback: {e}")),
                            Ok(_) => Err(format!("printwindow returned a black image; screen fallback: {e}")),
                        },
                    }
                }
            }
        }
    }
}

/// Window-only capture for `--region`-less `shot`, reporting the method used.
pub fn capture_region(x: i32, y: i32, w: i32, h: i32) -> Result<Capture, String> {
    Ok(Capture {
        image: capture_screen(x, y, w, h)?,
        method: "screen_fallback",
    })
}

/// Keep the RECT import meaningful for callers that pass bounds around.
pub fn rect_of(r: RECT) -> (i32, i32, i32, i32) {
    (r.left, r.top, r.right - r.left, r.bottom - r.top)
}

// ---------------------------------------------------------------- command layer

/// Minimal standard base64 encoder (RFC 4648 alphabet, with padding).
///
/// Only used to hand a PNG to a caller that wants it inline, so a dependency
/// for one function is not worth it.
pub fn base64_public(data: &[u8]) -> String {
    base64(data)
}

fn base64(data: &[u8]) -> String {
    const ALPHABET: &[u8; 64] =
        b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity((data.len() + 2) / 3 * 4);
    for chunk in data.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = *chunk.get(1).unwrap_or(&0) as u32;
        let b2 = *chunk.get(2).unwrap_or(&0) as u32;
        let n = (b0 << 16) | (b1 << 8) | b2;
        out.push(ALPHABET[((n >> 18) & 0x3F) as usize] as char);
        out.push(ALPHABET[((n >> 12) & 0x3F) as usize] as char);
        if chunk.len() > 1 {
            out.push(ALPHABET[((n >> 6) & 0x3F) as usize] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(ALPHABET[(n & 0x3F) as usize] as char);
        } else {
            out.push('=');
        }
    }
    out
}

/// Parse `--region x,y,w,h`.
fn parse_region(text: &str) -> Result<(i32, i32, i32, i32), String> {
    let parts: Vec<&str> = text.split(',').map(|s| s.trim()).collect();
    if parts.len() != 4 {
        return Err("--region needs x,y,w,h".into());
    }
    let mut v = [0i32; 4];
    for (i, p) in parts.iter().enumerate() {
        v[i] = p.parse().map_err(|_| format!("bad number '{p}' in --region"))?;
    }
    Ok((v[0], v[1], v[2], v[3]))
}

/// Screen rectangle of the first UIA element whose name contains `name`.
///
/// Used by `shot --element`: the element is located through UIA and then the
/// window capture is cropped to its rectangle, the same contract the old
/// pcc-based build had.
fn element_rect(
    target: &crate::observe::Target,
    name: &str,
) -> Result<(i32, i32, i32, i32), String> {
    let found = crate::uia::with_uia(|client| {
        let top = match target.handle() {
            Some(h) => crate::uia::element_from_hwnd(client, h),
            None => target
                .title
                .as_deref()
                .and_then(|t| crate::uia::element_from_title(client, t)),
        }?;
        let hits = crate::uia::find_by_name(&top, client, name, 1);
        hits.into_iter().next().and_then(|n| n.rect)
    })
    .flatten();
    match found {
        Some((x, y, w, h)) if w > 0 && h > 0 => Ok((x, y, w, h)),
        Some((_, _, w, h)) => Err(format!("element '{name}' has an empty rect ({w}x{h})")),
        None => Err(format!("no element matching '{name}'")),
    }
}

/// `shot` — capture a window, a screen region, or the full primary display.
///
/// Window captures walk the black-image fallback chain; `--capture` forces one
/// step for comparison testing. `--base64` folds the PNG into the JSON.
pub fn shot(
    target: &crate::observe::Target,
    region: Option<&str>,
    out_path: Option<&str>,
    base64_out: bool,
    capture_mode: &str,
    element: Option<&str>,
) -> crate::json::Envelope {
    let command = "shot";
    if !is_valid_capture_mode(capture_mode) {
        return crate::json::Envelope::usage(
            command,
            format!("--capture must be auto|printwindow|wgc|screen, got '{capture_mode}'"),
        );
    }
    // `--element` crops to one UIA element's rectangle. It is resolved first
    // because it also supplies the capture area, and an unknown element name
    // must be an error rather than a full-window shot.
    if let Some(name) = element {
        if target.is_empty() {
            return crate::json::Envelope::usage(command, "--element needs --title or --hwnd");
        }
        let (x, y, w, h) = match element_rect(target, name) {
            Ok(r) => r,
            Err(e) => return crate::json::Envelope::fail(command, e),
        };
        let capture = match capture_region(x, y, w, h) {
            Ok(c) => c,
            Err(e) => return crate::json::Envelope::fail(command, e),
        };
        return finish_shot(
            command,
            capture.image,
            capture.method,
            Some(name.to_string()),
            out_path,
            base64_out,
        );
    }
    let (image, method, element) = if let Some(r) = region {
        let (x, y, w, h) = match parse_region(r) {
            Ok(v) => v,
            Err(e) => return crate::json::Envelope::usage(command, e),
        };
        match capture_region(x, y, w, h) {
            Ok(c) => (c.image, c.method, None),
            Err(e) => return crate::json::Envelope::fail(command, e),
        }
    } else if !target.is_empty() {
        let hwnd = match target.handle() {
            Some(h) => h,
            None => {
                return crate::json::Envelope::not_found(
                    command,
                    format!("no visible window matching '{}'", target.title.clone().unwrap_or_default()),
                )
            }
        };
        match capture_auto(hwnd, capture_mode) {
            Ok(c) => (c.image, c.method, None),
            Err(e) => return crate::json::Envelope::fail(command, e),
        }
    } else {
        let (w, h) = crate::native::screen_size();
        match capture_region(0, 0, w, h) {
            Ok(c) => (c.image, c.method, None),
            Err(e) => return crate::json::Envelope::fail(command, e),
        }
    };

    finish_shot(command, image, method, element, out_path, base64_out)
}

/// Write the PNG and build the `shot` envelope: shared by every capture path.
fn finish_shot(
    command: &str,
    image: Image,
    method: &str,
    element: Option<String>,
    out_path: Option<&str>,
    base64_out: bool,
) -> crate::json::Envelope {
    // Write the PNG, either where asked or beside the temp directory default.
    let path = match out_path {
        Some(p) => p.to_string(),
        None => std::env::temp_dir().join("xcua-shot.png").display().to_string(),
    };
    let png = match image.to_png() {
        Ok(p) => p,
        Err(e) => return crate::json::Envelope::fail(command, e),
    };
    if let Err(e) = std::fs::write(&path, &png) {
        return crate::json::Envelope::fail(command, format!("cannot write {path}: {e}"));
    }

    let mut pairs = vec![
        ("path".to_string(), crate::json::Value::Str(path)),
        (
            "size".to_string(),
            crate::json::Value::obj(vec![
                ("width", crate::json::Value::Int(image.width as i64)),
                ("height", crate::json::Value::Int(image.height as i64)),
            ]),
        ),
        ("capture_method".to_string(), crate::json::Value::Str(method.to_string())),
        ("black_image".to_string(), crate::json::Value::Bool(image.is_black())),
        ("bytes".to_string(), crate::json::Value::Int(png.len() as i64)),
    ];
    if let Some(e) = element {
        pairs.push(("element".to_string(), crate::json::Value::Str(e)));
    }
    if base64_out {
        pairs.push(("base64".to_string(), crate::json::Value::Str(base64(&png))));
    }
    crate::json::Envelope::ok(command, crate::json::Value::Object(pairs))
}
#[cfg(test)]
mod tests {
    use super::*;

    /// A solid frame of one colour, for the black-detection tests.
    fn solid(w: u32, h: u32, rgba: [u8; 4]) -> Image {
        let mut pixels = Vec::with_capacity((w * h * 4) as usize);
        for _ in 0..(w * h) {
            pixels.extend_from_slice(&rgba);
        }
        Image {
            width: w,
            height: h,
            rgba: pixels,
        }
    }

    #[test]
    fn all_black_frame_is_detected() {
        let img = solid(64, 64, [0, 0, 0, 255]);
        assert!(img.is_black(), "a fully black frame must be detected");
        assert_eq!(img.black_ratio(), 1.0);
    }

    #[test]
    fn near_black_frame_is_detected() {
        // Luma 12 is the threshold boundary; 6 is comfortably below it.
        let img = solid(64, 64, [6, 6, 6, 255]);
        assert!(img.is_black());
    }

    #[test]
    fn white_frame_is_not_black() {
        let img = solid(64, 64, [255, 255, 255, 255]);
        assert!(!img.is_black());
        assert_eq!(img.black_ratio(), 0.0);
    }

    #[test]
    fn normal_text_frame_is_not_black() {
        // Mostly white with a few dark "glyph" rows — the shape a real capture
        // takes, and the case that must never be mistaken for a black frame.
        let (w, h) = (80u32, 40u32);
        let mut pixels = Vec::with_capacity((w * h * 4) as usize);
        for y in 0..h {
            for x in 0..w {
                let dark = (y / 8) % 2 == 0 && x % 7 < 3;
                if dark {
                    pixels.extend_from_slice(&[20, 20, 20, 255]);
                } else {
                    pixels.extend_from_slice(&[250, 250, 250, 255]);
                }
            }
        }
        let img = Image {
            width: w,
            height: h,
            rgba: pixels,
        };
        assert!(!img.is_black(), "a normal capture must not be called black");
    }

    #[test]
    fn black_threshold_is_the_documented_98_percent() {
        // Exactly 97% dark must pass; 99% must not. Built from a 100x100 frame
        // so the ratio is exact.
        let (w, h) = (100u32, 100u32);
        let mut pixels = Vec::with_capacity((w * h * 4) as usize);
        for i in 0..(w * h) {
            if i < 9_700 {
                pixels.extend_from_slice(&[0, 0, 0, 255]);
            } else {
                pixels.extend_from_slice(&[255, 255, 255, 255]);
            }
        }
        let img = Image {
            width: w,
            height: h,
            rgba: pixels,
        };
        assert!(!img.is_black(), "97% dark is under the 98% threshold");
        assert!((img.black_ratio() - 0.97).abs() < 0.001);
    }

    #[test]
    fn empty_image_is_not_black() {
        let img = Image {
            width: 0,
            height: 0,
            rgba: Vec::new(),
        };
        assert!(!img.is_black());
    }

    #[test]
    fn base64_round_trips_known_input() {
        // RFC 4648 test vectors.
        assert_eq!(base64(b""), "");
        assert_eq!(base64(b"f"), "Zg==");
        assert_eq!(base64(b"fo"), "Zm8=");
        assert_eq!(base64(b"foo"), "Zm9v");
        assert_eq!(base64(b"foob"), "Zm9vYg==");
        assert_eq!(base64(b"fooba"), "Zm9vYmE=");
        assert_eq!(base64(b"foobar"), "Zm9vYmFy");
    }

    #[test]
    fn png_encoding_produces_a_real_png() {
        let img = solid(8, 8, [10, 200, 30, 255]);
        let png = img.to_png().expect("encode");
        // PNG signature.
        assert_eq!(&png[..8], &[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]);
        assert!(png.len() > 8);
    }

    #[test]
    fn region_parser_accepts_and_rejects() {
        assert_eq!(parse_region("10,20,300,400"), Ok((10, 20, 300, 400)));
        assert_eq!(parse_region(" 1 , 2 , 3 , 4 "), Ok((1, 2, 3, 4)));
        assert!(parse_region("1,2,3").is_err());
        assert!(parse_region("a,b,c,d").is_err());
    }
}
