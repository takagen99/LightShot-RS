//! GDI capture of the whole virtual screen. Coordinates are physical pixels because winit makes
//! the process per-monitor DPI aware before the first capture can run.
//!
//! On an HDR desktop GDI returns Windows' own SDR conversion, which looks washed out; the HDR
//! tone-mapping path of the C# app is not part of this port.

use super::{Frame, MonitorRect, bgra_to_rgba};
use windows_sys::Win32::Foundation::{LPARAM, POINT, RECT};
use windows_sys::Win32::Graphics::Gdi::{
    EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITOR_DEFAULTTOPRIMARY, MONITORINFO,
    MonitorFromPoint,
};
use windows_sys::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows_sys::Win32::UI::WindowsAndMessaging::GetCursorPos;
use windows_sys::core::BOOL;
use crate::annotate::Canvas;
use windows_sys::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BitBlt, CAPTUREBLT, CreateCompatibleBitmap,
    CreateCompatibleDC, DIB_RGB_COLORS, DeleteDC, DeleteObject, GetDC, GetDIBits, HGDIOBJ,
    ReleaseDC, SRCCOPY, SelectObject,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GetSystemMetrics, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN,
};

fn to_monitor_rect(r: &RECT) -> MonitorRect {
    MonitorRect {
        x: r.left,
        y: r.top,
        width: (r.right - r.left).max(0) as u32,
        height: (r.bottom - r.top).max(0) as u32,
    }
}

unsafe extern "system" fn collect_monitor(
    _monitor: HMONITOR,
    _dc: HDC,
    rect: *mut RECT,
    data: LPARAM,
) -> BOOL {
    // SAFETY: `data` is the &mut Vec passed to EnumDisplayMonitors below, alive for the whole
    // enumeration, and Windows hands a valid RECT pointer for each monitor.
    unsafe {
        let list = &mut *(data as *mut Vec<MonitorRect>);
        if let Some(r) = rect.as_ref() {
            list.push(to_monitor_rect(r));
        }
    }
    1
}

pub fn monitors() -> Vec<MonitorRect> {
    let mut list: Vec<MonitorRect> = Vec::new();
    // SAFETY: the callback only writes into `list`, which outlives the call.
    unsafe {
        EnumDisplayMonitors(
            std::ptr::null_mut(),
            std::ptr::null(),
            Some(collect_monitor),
            &mut list as *mut Vec<MonitorRect> as LPARAM,
        );
    }
    list
}

pub fn work_area_at_cursor() -> Option<(MonitorRect, f32)> {
    // SAFETY: plain queries writing into the local structs passed by pointer.
    unsafe {
        let mut p = POINT { x: 0, y: 0 };
        GetCursorPos(&mut p);
        let monitor = MonitorFromPoint(p, MONITOR_DEFAULTTOPRIMARY);
        let mut info: MONITORINFO = std::mem::zeroed();
        info.cbSize = size_of::<MONITORINFO>() as u32;
        let (mut dpi_x, mut dpi_y) = (96u32, 96u32);
        GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi_x, &mut dpi_y);
        let scale = dpi_x.max(96) as f32 / 96.0;
        (GetMonitorInfoW(monitor, &mut info) != 0).then(|| (to_monitor_rect(&info.rcWork), scale))
    }
}

pub fn capture() -> Result<Frame, String> {
    // SAFETY: GetSystemMetrics only reads system values.
    let (x, y, w, h) = unsafe {
        (
            GetSystemMetrics(SM_XVIRTUALSCREEN),
            GetSystemMetrics(SM_YVIRTUALSCREEN),
            GetSystemMetrics(SM_CXVIRTUALSCREEN),
            GetSystemMetrics(SM_CYVIRTUALSCREEN),
        )
    };
    if w <= 0 || h <= 0 {
        return Err(format!("the virtual screen has no size ({w} x {h})"));
    }
    let mut pixels = vec![0u8; w as usize * h as usize * 4];

    // SAFETY: every GDI object is created and released inside this block; GetDIBits writes at
    // most h rows of w 32-bit pixels, which is exactly the size of `pixels`.
    let rows = unsafe {
        let screen = GetDC(std::ptr::null_mut());
        if screen.is_null() {
            return Err("GetDC failed".into());
        }
        let memory = CreateCompatibleDC(screen);
        let bitmap = CreateCompatibleBitmap(screen, w, h);
        let previous = SelectObject(memory, bitmap as HGDIOBJ);
        let copied = BitBlt(memory, 0, 0, w, h, screen, x, y, SRCCOPY | CAPTUREBLT);
        SelectObject(memory, previous);

        let mut info: BITMAPINFO = std::mem::zeroed();
        info.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
        info.bmiHeader.biWidth = w;
        info.bmiHeader.biHeight = -h; // top-down rows
        info.bmiHeader.biPlanes = 1;
        info.bmiHeader.biBitCount = 32;
        info.bmiHeader.biCompression = BI_RGB;
        let rows = if copied != 0 {
            GetDIBits(
                memory,
                bitmap,
                0,
                h as u32,
                pixels.as_mut_ptr().cast(),
                &mut info,
                DIB_RGB_COLORS,
            )
        } else {
            0
        };
        DeleteObject(bitmap as HGDIOBJ);
        DeleteDC(memory);
        ReleaseDC(std::ptr::null_mut(), screen);
        rows
    };
    if rows != h {
        return Err(format!("screen copy failed (got {rows} of {h} rows)"));
    }
    bgra_to_rgba(&mut pixels);
    Ok(Frame {
        x,
        y,
        image: Canvas { width: w as u32, height: h as u32, rgba: pixels },
    })
}
