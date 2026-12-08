use std::cell::RefCell;
use std::path::PathBuf;
use std::ptr::null_mut;
use std::rc::Rc;
use std::time::{Duration, Instant};

use egui::{
    Context, CursorIcon, Event, Key, Modifiers, MouseWheelSource, MouseWheelUnit, OutputCommand,
    PointerButton, Pos2, RawInput, Rect, TouchPhase, ViewportId, ViewportInfo, pos2, vec2,
};
use windows::Win32::Foundation::{
    COLORREF, HANDLE, HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM,
};
use windows::Win32::Graphics::Dwm::{DWMWA_USE_IMMERSIVE_DARK_MODE, DwmSetWindowAttribute};
use windows::Win32::Graphics::Gdi::{
    AC_SRC_ALPHA, AC_SRC_OVER, BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BLENDFUNCTION, BeginPaint,
    BitBlt, CreateCompatibleDC, CreateDIBSection, DIB_RGB_COLORS, DeleteDC, DeleteObject, EndPaint,
    GetDC, HBITMAP, HDC, HGDIOBJ, MONITOR_DEFAULTTOPRIMARY, MONITORINFO, MonitorFromPoint,
    MonitorFromWindow, PAINTSTRUCT, ReleaseDC, SRCCOPY, ScreenToClient, SelectObject, ValidateRect,
};
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Memory::{
    GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock,
};
use windows::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, GetDpiForWindow, SetProcessDpiAwarenessContext,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, ReleaseCapture, SetCapture, TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent,
    VK_ADD, VK_BACK, VK_CONTROL, VK_DELETE, VK_DOWN, VK_END, VK_ESCAPE, VK_F5, VK_F11, VK_HOME,
    VK_LEFT, VK_MENU, VK_NEXT, VK_OEM_4, VK_OEM_6, VK_OEM_MINUS, VK_OEM_PLUS, VK_PRIOR, VK_RETURN,
    VK_RIGHT, VK_SHIFT, VK_SPACE, VK_SUBTRACT, VK_TAB, VK_UP,
};
use windows::Win32::UI::Shell::{DragAcceptFiles, DragFinish, DragQueryFileW, HDROP};
use windows::Win32::UI::WindowsAndMessaging::{
    CS_DBLCLKS, CS_HREDRAW, CS_VREDRAW, CreateIcon, CreateWindowExW, DefWindowProcW,
    DispatchMessageW, GWL_EXSTYLE, GWL_STYLE, GetClientRect, GetMessageW, GetWindowLongPtrW,
    GetWindowRect, HICON, HTCLIENT, IDC_ARROW, IDC_HAND, IDC_IBEAM, IDC_SIZEALL, LoadCursorW,
    MSG, PM_REMOVE, PeekMessageW, PostMessageW, PostQuitMessage, RegisterClassExW, SW_SHOW,
    SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOZORDER, SWP_SHOWWINDOW, SetCursor, SetForegroundWindow,
    SetTimer, SetWindowLongPtrW, SetWindowPos, SetWindowTextW, TranslateMessage, ULW_ALPHA,
    UpdateLayeredWindow, WM_APP, WM_CHAR, WM_CLOSE, WM_DESTROY, WM_DPICHANGED, WM_DROPFILES,
    WM_ERASEBKGND, WM_GETMINMAXINFO, WM_KEYDOWN, WM_KEYUP, WM_KILLFOCUS, WM_LBUTTONDBLCLK,
    WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MBUTTONDBLCLK, WM_MBUTTONDOWN, WM_MBUTTONUP, WM_MOUSEHWHEEL,
    WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_PAINT, WM_RBUTTONDOWN, WM_RBUTTONUP, WM_SETCURSOR, WM_SETFOCUS,
    WM_SIZE, WM_SYSKEYDOWN, WM_SYSKEYUP, WM_TIMER, WM_XBUTTONDOWN, WM_XBUTTONUP, WNDCLASSEXW,
    WS_CLIPCHILDREN, WS_EX_APPWINDOW, WS_EX_LAYERED, WS_OVERLAPPEDWINDOW, WS_POPUP, WS_VISIBLE,
};
use windows::core::{HSTRING, w};

use crate::app::{PicassoApp, WindowAction};
use crate::sw_renderer::{SoftRenderer, color32_to_pbgra};

const WM_APP_REPAINT: u32 = WM_APP + 1;
const WM_MOUSELEAVE: u32 = 0x02A3;
const TIMER_REPAINT_ID: usize = 1;

struct DibSurface {
    mem_dc: HDC,
    bitmap: HBITMAP,
    old_obj: HGDIOBJ,
    bits: *mut u32,
    width: usize,
    height: usize,
}

impl DibSurface {
    fn new(width: usize, height: usize) -> Self {
        let w = width.max(1);
        let h = height.max(1);
        unsafe {
            let screen_dc = GetDC(None);
            let mem_dc = CreateCompatibleDC(Some(screen_dc));
            ReleaseDC(None, screen_dc);

            let bmi = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: w as i32,
                    biHeight: -(h as i32), // Top-down DIB
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB.0,
                    biSizeImage: 0,
                    biXPelsPerMeter: 0,
                    biYPelsPerMeter: 0,
                    biClrUsed: 0,
                    biClrImportant: 0,
                },
                bmiColors: [Default::default()],
            };

            let mut raw_bits: *mut std::ffi::c_void = null_mut();
            let bitmap = CreateDIBSection(
                Some(mem_dc),
                &bmi,
                DIB_RGB_COLORS,
                &mut raw_bits,
                None,
                0,
            )
            .expect("CreateDIBSection failed");
            let old_obj = SelectObject(mem_dc, bitmap.into());

            Self {
                mem_dc,
                bitmap,
                old_obj,
                bits: raw_bits.cast::<u32>(),
                width: w,
                height: h,
            }
        }
    }

    fn pixels_mut(&mut self) -> &mut [u32] {
        unsafe { std::slice::from_raw_parts_mut(self.bits, self.width * self.height) }
    }
}

impl Drop for DibSurface {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.mem_dc, self.old_obj);
            let _ = DeleteObject(self.bitmap.into());
            let _ = DeleteDC(self.mem_dc);
        }
    }
}

struct HostState {
    hwnd: HWND,
    ctx: Context,
    app: PicassoApp,
    renderer: SoftRenderer,
    dib: DibSurface,
    start_time: Instant,
    ppp: f32,
    width_px: usize,
    height_px: usize,
    events: Vec<Event>,
    focused: bool,
    mouse_tracked: bool,
    current_cursor: CursorIcon,
    needs_redraw: bool,
    repaint_deadline: Option<Instant>,
    is_layered: bool,
    borderless_rect: RECT,
    framed_rect: Option<RECT>,
}

impl HostState {
    fn current_modifiers() -> Modifiers {
        unsafe {
            let ctrl = (GetKeyState(VK_CONTROL.0 as i32) as u16 & 0x8000) != 0;
            let shift = (GetKeyState(VK_SHIFT.0 as i32) as u16 & 0x8000) != 0;
            let alt = (GetKeyState(VK_MENU.0 as i32) as u16 & 0x8000) != 0;
            Modifiers {
                alt,
                ctrl,
                shift,
                mac_cmd: false,
                command: ctrl,
            }
        }
    }

    fn ensure_dib(&mut self) {
        let w = self.width_px.max(1);
        let h = self.height_px.max(1);
        if self.dib.width != w || self.dib.height != h {
            self.dib = DibSurface::new(w, h);
        }
    }

    fn render_and_present(&mut self) {
        self.ensure_dib();
        self.needs_redraw = false;
        self.repaint_deadline = None;

        let ppp = self.ppp.max(1.0);
        let screen_size_pts = vec2(self.width_px as f32 / ppp, self.height_px as f32 / ppp);
        let screen_rect = Rect::from_min_size(Pos2::ZERO, screen_size_pts);

        let mut vp_info = ViewportInfo::default();
        vp_info.native_pixels_per_point = Some(ppp);
        vp_info.focused = Some(self.focused);
        vp_info.inner_rect = Some(screen_rect);

        let mut raw_input = RawInput {
            viewport_id: ViewportId::ROOT,
            screen_rect: Some(screen_rect),
            max_texture_side: Some(4096),
            time: Some(self.start_time.elapsed().as_secs_f64()),
            predicted_dt: 1.0 / 60.0,
            events: std::mem::take(&mut self.events),
            focused: self.focused,
            ..Default::default()
        };
        raw_input.viewports.insert(ViewportId::ROOT, vp_info);

        let full_output = self.ctx.run_ui(raw_input, |ui| {
            self.app.ui(ui);
        });

        self.current_cursor = full_output.platform_output.cursor_icon;
        for cmd in full_output.platform_output.commands {
            if let OutputCommand::CopyText(text) = cmd {
                copy_to_clipboard(&text);
            }
        }

        let actions = self.app.take_actions();
        let mut close_requested = false;
        for act in actions {
            match act {
                WindowAction::SetTitle(t) => unsafe {
                    let wt = HSTRING::from(t);
                    let _ = SetWindowTextW(self.hwnd, &wt);
                },
                WindowAction::SetBorderless(borderless) => {
                    self.apply_window_mode(borderless, false);
                }
                WindowAction::SetFullscreen(fs) => {
                    let borderless = self.app.is_borderless_layered();
                    self.apply_window_mode(borderless, fs);
                }
                WindowAction::Close => {
                    close_requested = true;
                }
            }
        }
        if close_requested {
            unsafe {
                let _ = PostMessageW(Some(self.hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
            }
            return;
        }

        if let Some(vp_out) = full_output.viewport_output.get(&ViewportId::ROOT) {
            if vp_out.repaint_delay.is_zero() {
                self.needs_redraw = true;
                unsafe {
                    let _ = PostMessageW(Some(self.hwnd), WM_APP_REPAINT, WPARAM(0), LPARAM(0));
                }
            } else if vp_out.repaint_delay < Duration::from_secs(60) {
                let ms = vp_out.repaint_delay.as_millis().clamp(1, 60_000) as u32;
                self.repaint_deadline = Some(Instant::now() + vp_out.repaint_delay);
                unsafe {
                    SetTimer(Some(self.hwnd), TIMER_REPAINT_ID, ms, None);
                }
            }
        }

        let clipped = self.ctx.tessellate(full_output.shapes, ppp);
        let clear_col = color32_to_pbgra(self.app.backdrop_color());
        let photo_params = self.app.photo_paint_params(ppp);
        let w = self.width_px.max(1);
        let h = self.height_px.max(1);
        self.renderer.render(
            self.dib.pixels_mut(),
            w,
            h,
            clear_col,
            photo_params.as_ref(),
            ppp,
            clipped,
            full_output.textures_delta,
        );

        self.present_dib();
    }

    fn present_dib(&self) {
        unsafe {
            if self.is_layered {
                let mut wr = RECT::default();
                let _ = GetWindowRect(self.hwnd, &mut wr);
                let dst_pt = POINT {
                    x: wr.left,
                    y: wr.top,
                };
                let sz = SIZE {
                    cx: self.width_px as i32,
                    cy: self.height_px as i32,
                };
                let src_pt = POINT { x: 0, y: 0 };
                let blend = BLENDFUNCTION {
                    BlendOp: AC_SRC_OVER as u8,
                    BlendFlags: 0,
                    SourceConstantAlpha: 255,
                    AlphaFormat: AC_SRC_ALPHA as u8,
                };
                let screen_dc = GetDC(None);
                let _ = UpdateLayeredWindow(
                    self.hwnd,
                    Some(screen_dc),
                    Some(&dst_pt),
                    Some(&sz),
                    Some(self.dib.mem_dc),
                    Some(&src_pt),
                    COLORREF(0),
                    Some(&blend),
                    ULW_ALPHA,
                );
                ReleaseDC(None, screen_dc);
            } else {
                let hdc = GetDC(Some(self.hwnd));
                let _ = BitBlt(
                    hdc,
                    0,
                    0,
                    self.width_px as i32,
                    self.height_px as i32,
                    Some(self.dib.mem_dc),
                    0,
                    0,
                    SRCCOPY,
                );
                ReleaseDC(Some(self.hwnd), hdc);
            }
        }
    }

    fn apply_window_mode(&mut self, borderless: bool, fullscreen: bool) {
        unsafe {
            let hmon = MonitorFromWindow(self.hwnd, MONITOR_DEFAULTTOPRIMARY);
            let mut mi = MONITORINFO {
                cbSize: std::mem::size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            let _ = windows::Win32::Graphics::Gdi::GetMonitorInfoW(hmon, &mut mi);

            if !self.is_layered && !fullscreen && borderless {
                let mut r = RECT::default();
                if GetWindowRect(self.hwnd, &mut r).is_ok() {
                    self.framed_rect = Some(r);
                }
            }

            if fullscreen {
                self.is_layered = false;
                SetWindowLongPtrW(self.hwnd, GWL_EXSTYLE, WS_EX_APPWINDOW.0 as isize);
                SetWindowLongPtrW(self.hwnd, GWL_STYLE, (WS_POPUP.0 | WS_VISIBLE.0) as isize);
                let mr = mi.rcMonitor;
                let _ = SetWindowPos(
                    self.hwnd,
                    None,
                    mr.left,
                    mr.top,
                    mr.right - mr.left,
                    mr.bottom - mr.top,
                    SWP_FRAMECHANGED | SWP_SHOWWINDOW,
                );
            } else if borderless {
                self.is_layered = true;
                self.borderless_rect = mi.rcWork;
                SetWindowLongPtrW(
                    self.hwnd,
                    GWL_EXSTYLE,
                    (WS_EX_LAYERED.0 | WS_EX_APPWINDOW.0) as isize,
                );
                SetWindowLongPtrW(self.hwnd, GWL_STYLE, (WS_POPUP.0 | WS_VISIBLE.0) as isize);
                let wr = self.borderless_rect;
                let _ = SetWindowPos(
                    self.hwnd,
                    None,
                    wr.left,
                    wr.top,
                    wr.right - wr.left,
                    wr.bottom - wr.top,
                    SWP_FRAMECHANGED | SWP_SHOWWINDOW,
                );
            } else {
                self.is_layered = false;
                SetWindowLongPtrW(self.hwnd, GWL_EXSTYLE, WS_EX_APPWINDOW.0 as isize);
                SetWindowLongPtrW(
                    self.hwnd,
                    GWL_STYLE,
                    (WS_OVERLAPPEDWINDOW.0 | WS_VISIBLE.0) as isize,
                );
                let dark: i32 = 1;
                let _ = DwmSetWindowAttribute(
                    self.hwnd,
                    DWMWA_USE_IMMERSIVE_DARK_MODE,
                    (&dark as *const i32).cast(),
                    std::mem::size_of::<i32>() as u32,
                );
                let fr = self.framed_rect.unwrap_or_else(|| {
                    let work = mi.rcWork;
                    let target_w = ((1200.0 * self.ppp).round() as i32).min(work.right - work.left - 40);
                    let target_h = ((780.0 * self.ppp).round() as i32).min(work.bottom - work.top - 40);
                    let x = work.left + ((work.right - work.left) - target_w) / 2;
                    let y = work.top + ((work.bottom - work.top) - target_h) / 2;
                    RECT {
                        left: x,
                        top: y,
                        right: x + target_w,
                        bottom: y + target_h,
                    }
                });
                let _ = SetWindowPos(
                    self.hwnd,
                    None,
                    fr.left,
                    fr.top,
                    fr.right - fr.left,
                    fr.bottom - fr.top,
                    SWP_FRAMECHANGED | SWP_SHOWWINDOW,
                );
            }

            let mut cr = RECT::default();
            if GetClientRect(self.hwnd, &mut cr).is_ok() {
                self.width_px = (cr.right - cr.left).max(1) as usize;
                self.height_px = (cr.bottom - cr.top).max(1) as usize;
            }
            self.needs_redraw = true;
            let _ = PostMessageW(Some(self.hwnd), WM_APP_REPAINT, WPARAM(0), LPARAM(0));
        }
    }
}

pub fn run_win32_app(
    ctx: Context,
    app: PicassoApp,
    icon_rgba: &[u8],
    icon_size: u32,
) {
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);

        let hinstance = GetModuleHandleW(None).expect("GetModuleHandleW failed");
        let class_name = w!("PicassoPhotoViewerWindowClass");

        let hicon = create_hicon(icon_rgba, icon_size);

        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: CS_HREDRAW | CS_VREDRAW | CS_DBLCLKS,
            lpfnWndProc: Some(wnd_proc),
            hInstance: hinstance.into(),
            hIcon: hicon,
            hIconSm: hicon,
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            lpszClassName: class_name,
            ..Default::default()
        };
        RegisterClassExW(&wc);

        // Determine primary monitor work area so borderless overlay sits cleanly over desktop
        let hmon = MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY);
        let mut mi = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        let _ = windows::Win32::Graphics::Gdi::GetMonitorInfoW(hmon, &mut mi);
        let work = mi.rcWork;
        let w = (work.right - work.left).max(640);
        let h = (work.bottom - work.top).max(480);

        let state = Rc::new(RefCell::new(HostState {
            hwnd: HWND(null_mut()),
            ctx: ctx.clone(),
            app,
            renderer: SoftRenderer::new(),
            dib: DibSurface::new(w as usize, h as usize),
            start_time: Instant::now(),
            ppp: 1.0,
            width_px: w as usize,
            height_px: h as usize,
            events: Vec::new(),
            focused: true,
            mouse_tracked: false,
            current_cursor: CursorIcon::Default,
            needs_redraw: true,
            repaint_deadline: None,
            is_layered: true,
            borderless_rect: work,
            framed_rect: None,
        }));

        let state_ptr = Rc::into_raw(Rc::clone(&state));
        let hwnd = CreateWindowExW(
            WS_EX_LAYERED | WS_EX_APPWINDOW,
            class_name,
            w!("Picasso — Modern Picasa Photo Viewer"),
            WS_POPUP | WS_CLIPCHILDREN,
            work.left,
            work.top,
            w,
            h,
            None,
            None,
            Some(hinstance.into()),
            Some(state_ptr.cast()),
        )
        .expect("CreateWindowExW failed");

        state.borrow_mut().hwnd = hwnd;
        let dpi = GetDpiForWindow(hwnd);
        if dpi > 0 {
            state.borrow_mut().ppp = dpi as f32 / 96.0;
        }
        DragAcceptFiles(hwnd, true);

        let hwnd_raw = hwnd.0 as usize;
        ctx.set_request_repaint_callback(move |_info| {
            let _ = PostMessageW(Some(HWND(hwnd_raw as *mut _)), WM_APP_REPAINT, WPARAM(0), LPARAM(0));
        });

        // Paint Frame 1 BEFORE showing the window so there is zero empty/opaque flash!
        state.borrow_mut().render_and_present();
        let _ = windows::Win32::UI::WindowsAndMessaging::ShowWindow(hwnd, SW_SHOW);
        let _ = SetForegroundWindow(hwnd);

        let mut msg = MSG::default();
        loop {
            let ret = GetMessageW(&mut msg, None, 0, 0);
            if ret.0 <= 0 {
                break;
            }
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);

            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                if msg.message == windows::Win32::UI::WindowsAndMessaging::WM_QUIT {
                    break;
                }
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }

            let should_draw = {
                let s = state.borrow();
                s.needs_redraw
                    || s.repaint_deadline
                        .is_some_and(|d| Instant::now() >= d)
            };
            if should_draw {
                state.borrow_mut().render_and_present();
            }
        }

        // Balance the Rc::into_raw passed into CreateWindowExW
        let _ = Rc::from_raw(state_ptr);
    }
}

unsafe extern "system" fn wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    unsafe {
        if msg == windows::Win32::UI::WindowsAndMessaging::WM_NCCREATE {
            let cs = &*(lparam.0 as *const windows::Win32::UI::WindowsAndMessaging::CREATESTRUCTW);
            SetWindowLongPtrW(
                hwnd,
                windows::Win32::UI::WindowsAndMessaging::GWLP_USERDATA,
                cs.lpCreateParams as isize,
            );
            return DefWindowProcW(hwnd, msg, wparam, lparam);
        }

        let ptr = GetWindowLongPtrW(hwnd, windows::Win32::UI::WindowsAndMessaging::GWLP_USERDATA)
            as *const RefCell<HostState>;
        if ptr.is_null() {
            return DefWindowProcW(hwnd, msg, wparam, lparam);
        }

        let state = &*ptr;
        match msg {
            WM_ERASEBKGND => LRESULT(1),
            WM_APP_REPAINT => {
                if let Ok(mut s) = state.try_borrow_mut() {
                    s.needs_redraw = true;
                }
                LRESULT(0)
            }
            WM_TIMER => {
                if wparam.0 == TIMER_REPAINT_ID
                    && let Ok(mut s) = state.try_borrow_mut()
                {
                    s.needs_redraw = true;
                }
                LRESULT(0)
            }
            WM_PAINT => {
                if let Ok(s) = state.try_borrow_mut() {
                    if s.is_layered {
                        let _ = ValidateRect(Some(hwnd), None);
                        s.present_dib();
                    } else {
                        let mut ps = PAINTSTRUCT::default();
                        let hdc = BeginPaint(hwnd, &mut ps);
                        let _ = BitBlt(
                            hdc,
                            0,
                            0,
                            s.width_px as i32,
                            s.height_px as i32,
                            Some(s.dib.mem_dc),
                            0,
                            0,
                            SRCCOPY,
                        );
                        let _ = EndPaint(hwnd, &ps);
                    }
                }
                LRESULT(0)
            }
            WM_SIZE => {
                let w = (lparam.0 & 0xFFFF) as u16 as usize;
                let h = ((lparam.0 >> 16) & 0xFFFF) as u16 as usize;
                if w > 0 && h > 0
                    && let Ok(mut s) = state.try_borrow_mut()
                {
                    s.width_px = w;
                    s.height_px = h;
                    s.needs_redraw = true;
                }
                LRESULT(0)
            }
            WM_DPICHANGED => {
                let new_dpi = (wparam.0 & 0xFFFF) as u16 as f32;
                let suggested = &*(lparam.0 as *const RECT);
                if let Ok(mut s) = state.try_borrow_mut() {
                    if new_dpi > 0.0 {
                        s.ppp = new_dpi / 96.0;
                    }
                    s.needs_redraw = true;
                }
                let _ = SetWindowPos(
                    hwnd,
                    None,
                    suggested.left,
                    suggested.top,
                    suggested.right - suggested.left,
                    suggested.bottom - suggested.top,
                    SWP_NOZORDER | SWP_NOACTIVATE,
                );
                LRESULT(0)
            }
            WM_GETMINMAXINFO => {
                let mmi = &mut *(lparam.0 as *mut windows::Win32::UI::WindowsAndMessaging::MINMAXINFO);
                mmi.ptMinTrackSize = POINT { x: 480, y: 360 };
                LRESULT(0)
            }
            WM_SETFOCUS => {
                if let Ok(mut s) = state.try_borrow_mut() {
                    s.focused = true;
                    s.events.push(Event::WindowFocused(true));
                    s.needs_redraw = true;
                }
                LRESULT(0)
            }
            WM_KILLFOCUS => {
                if let Ok(mut s) = state.try_borrow_mut() {
                    s.focused = false;
                    s.events.push(Event::WindowFocused(false));
                    s.needs_redraw = true;
                }
                LRESULT(0)
            }
            WM_SETCURSOR => {
                if (lparam.0 & 0xFFFF) as u32 == HTCLIENT
                    && let Ok(s) = state.try_borrow()
                {
                    let cid = match s.current_cursor {
                        CursorIcon::PointingHand => IDC_HAND,
                        CursorIcon::Grab | CursorIcon::Grabbing | CursorIcon::AllScroll => {
                            IDC_SIZEALL
                        }
                        CursorIcon::Text => IDC_IBEAM,
                        _ => IDC_ARROW,
                    };
                    if let Ok(hc) = LoadCursorW(None, cid) {
                        SetCursor(Some(hc));
                    }
                    return LRESULT(1);
                }
                DefWindowProcW(hwnd, msg, wparam, lparam)
            }
            WM_MOUSEMOVE => {
                if let Ok(mut s) = state.try_borrow_mut() {
                    if !s.mouse_tracked {
                        let mut tme = TRACKMOUSEEVENT {
                            cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                            dwFlags: TME_LEAVE,
                            hwndTrack: hwnd,
                            dwHoverTime: 0,
                        };
                        let _ = TrackMouseEvent(&mut tme);
                        s.mouse_tracked = true;
                    }
                    let pos = client_pos(lparam, s.ppp);
                    s.events.push(Event::PointerMoved(pos));
                    s.needs_redraw = true;
                }
                LRESULT(0)
            }
            WM_MOUSELEAVE => {
                if let Ok(mut s) = state.try_borrow_mut() {
                    s.mouse_tracked = false;
                    s.events.push(Event::PointerGone);
                    s.needs_redraw = true;
                }
                LRESULT(0)
            }
            WM_LBUTTONDOWN | WM_LBUTTONDBLCLK | WM_LBUTTONUP | WM_RBUTTONDOWN | WM_RBUTTONUP
            | WM_MBUTTONDOWN | WM_MBUTTONDBLCLK | WM_MBUTTONUP | WM_XBUTTONDOWN | WM_XBUTTONUP => {
                if let Ok(mut s) = state.try_borrow_mut() {
                    let pos = client_pos(lparam, s.ppp);
                    let pressed = matches!(
                        msg,
                        WM_LBUTTONDOWN
                            | WM_LBUTTONDBLCLK
                            | WM_RBUTTONDOWN
                            | WM_MBUTTONDOWN
                            | WM_MBUTTONDBLCLK
                            | WM_XBUTTONDOWN
                    );
                    let btn = match msg {
                        WM_LBUTTONDOWN | WM_LBUTTONDBLCLK | WM_LBUTTONUP => PointerButton::Primary,
                        WM_RBUTTONDOWN | WM_RBUTTONUP => PointerButton::Secondary,
                        WM_MBUTTONDOWN | WM_MBUTTONDBLCLK | WM_MBUTTONUP => PointerButton::Middle,
                        _ => {
                            let xbtn = ((wparam.0 >> 16) & 0xFFFF) as u16;
                            if xbtn == 1 {
                                PointerButton::Extra1
                            } else {
                                PointerButton::Extra2
                            }
                        }
                    };
                    if pressed {
                        SetCapture(hwnd);
                    } else {
                        let _ = ReleaseCapture();
                    }
                    s.events.push(Event::PointerButton {
                        pos,
                        button: btn,
                        pressed,
                        modifiers: HostState::current_modifiers(),
                    });
                    s.needs_redraw = true;
                }
                LRESULT(0)
            }
            WM_MOUSEWHEEL | WM_MOUSEHWHEEL => {
                if let Ok(mut s) = state.try_borrow_mut() {
                    let delta_raw = ((wparam.0 >> 16) & 0xFFFF) as i16 as f32 / 120.0;
                    let delta = if msg == WM_MOUSEWHEEL {
                        vec2(0.0, delta_raw * 64.0)
                    } else {
                        vec2(-delta_raw * 64.0, 0.0)
                    };
                    let mut pt = POINT {
                        x: (lparam.0 & 0xFFFF) as i16 as i32,
                        y: ((lparam.0 >> 16) & 0xFFFF) as i16 as i32,
                    };
                    let _ = ScreenToClient(hwnd, &mut pt);
                    let pos = pos2(pt.x as f32 / s.ppp, pt.y as f32 / s.ppp);
                    s.events.push(Event::PointerMoved(pos));
                    s.events.push(Event::MouseWheel {
                        unit: MouseWheelUnit::Point,
                        delta,
                        phase: TouchPhase::Move,
                        source: MouseWheelSource::Wheel,
                        modifiers: HostState::current_modifiers(),
                    });
                    s.needs_redraw = true;
                }
                LRESULT(0)
            }
            WM_KEYDOWN | WM_SYSKEYDOWN | WM_KEYUP | WM_SYSKEYUP => {
                let pressed = msg == WM_KEYDOWN || msg == WM_SYSKEYDOWN;
                let vk = (wparam.0 & 0xFFFF) as u16;
                if let Some(key) = vk_to_egui_key(vk)
                    && let Ok(mut s) = state.try_borrow_mut()
                {
                    s.events.push(Event::Key {
                        key,
                        physical_key: Some(key),
                        pressed,
                        repeat: false,
                        modifiers: HostState::current_modifiers(),
                    });
                    s.needs_redraw = true;
                }
                if msg == WM_SYSKEYDOWN || msg == WM_SYSKEYUP {
                    DefWindowProcW(hwnd, msg, wparam, lparam)
                } else {
                    LRESULT(0)
                }
            }
            WM_CHAR => {
                let ch_u32 = wparam.0 as u32;
                if ch_u32 >= 32
                    && let Some(ch) = char::from_u32(ch_u32)
                    && let Ok(mut s) = state.try_borrow_mut()
                {
                    s.events.push(Event::Text(ch.to_string()));
                    s.needs_redraw = true;
                }
                LRESULT(0)
            }
            WM_DROPFILES => {
                let hdrop = HDROP(wparam.0 as *mut _);
                let count = DragQueryFileW(hdrop, u32::MAX, None);
                let mut paths = Vec::new();
                for idx in 0..count {
                    let len = DragQueryFileW(hdrop, idx, None);
                    if len > 0 {
                        let mut buf = vec![0u16; (len + 1) as usize];
                        DragQueryFileW(hdrop, idx, Some(&mut buf));
                        if let Ok(s) = String::from_utf16(&buf[..len as usize]) {
                            paths.push(PathBuf::from(s));
                        }
                    }
                }
                DragFinish(hdrop);
                if !paths.is_empty()
                    && let Ok(mut s) = state.try_borrow_mut()
                {
                    s.app.handle_dropped_paths(paths);
                    s.needs_redraw = true;
                }
                LRESULT(0)
            }
            WM_CLOSE => {
                let _ = windows::Win32::UI::WindowsAndMessaging::DestroyWindow(hwnd);
                LRESULT(0)
            }
            WM_DESTROY => {
                PostQuitMessage(0);
                LRESULT(0)
            }
            _ => DefWindowProcW(hwnd, msg, wparam, lparam),
        }
    }
}

#[inline]
fn client_pos(lparam: LPARAM, ppp: f32) -> Pos2 {
    let x = (lparam.0 & 0xFFFF) as i16 as f32;
    let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
    pos2(x / ppp.max(1.0), y / ppp.max(1.0))
}

fn vk_to_egui_key(vk: u16) -> Option<Key> {
    if vk == VK_LEFT.0 {
        return Some(Key::ArrowLeft);
    }
    if vk == VK_RIGHT.0 {
        return Some(Key::ArrowRight);
    }
    if vk == VK_UP.0 {
        return Some(Key::ArrowUp);
    }
    if vk == VK_DOWN.0 {
        return Some(Key::ArrowDown);
    }
    if vk == VK_ESCAPE.0 {
        return Some(Key::Escape);
    }
    if vk == VK_RETURN.0 {
        return Some(Key::Enter);
    }
    if vk == VK_SPACE.0 {
        return Some(Key::Space);
    }
    if vk == VK_BACK.0 {
        return Some(Key::Backspace);
    }
    if vk == VK_DELETE.0 {
        return Some(Key::Delete);
    }
    if vk == VK_TAB.0 {
        return Some(Key::Tab);
    }
    if vk == VK_HOME.0 {
        return Some(Key::Home);
    }
    if vk == VK_END.0 {
        return Some(Key::End);
    }
    if vk == VK_PRIOR.0 {
        return Some(Key::PageUp);
    }
    if vk == VK_NEXT.0 {
        return Some(Key::PageDown);
    }
    if vk == VK_F5.0 {
        return Some(Key::F5);
    }
    if vk == VK_F11.0 {
        return Some(Key::F11);
    }
    if vk == VK_OEM_PLUS.0 || vk == VK_ADD.0 {
        return Some(Key::Plus);
    }
    if vk == VK_OEM_MINUS.0 || vk == VK_SUBTRACT.0 {
        return Some(Key::Minus);
    }
    if vk == VK_OEM_4.0 {
        return Some(Key::OpenBracket);
    }
    if vk == VK_OEM_6.0 {
        return Some(Key::CloseBracket);
    }
    match vk {
        0x30 => Some(Key::Num0),
        0x31 => Some(Key::Num1),
        0x32 => Some(Key::Num2),
        0x33 => Some(Key::Num3),
        0x34 => Some(Key::Num4),
        0x35 => Some(Key::Num5),
        0x36 => Some(Key::Num6),
        0x37 => Some(Key::Num7),
        0x38 => Some(Key::Num8),
        0x39 => Some(Key::Num9),
        0x41 => Some(Key::A),
        0x42 => Some(Key::B),
        0x43 => Some(Key::C),
        0x44 => Some(Key::D),
        0x45 => Some(Key::E),
        0x46 => Some(Key::F),
        0x48 => Some(Key::H),
        0x49 => Some(Key::I),
        0x4F => Some(Key::O),
        0x50 => Some(Key::P),
        0x51 => Some(Key::Q),
        0x53 => Some(Key::S),
        0x54 => Some(Key::T),
        0x57 => Some(Key::W),
        _ => None,
    }
}

fn create_hicon(rgba: &[u8], size: u32) -> HICON {
    let px_count = (size * size) as usize;
    if rgba.len() < px_count * 4 {
        return HICON(null_mut());
    }
    let mut bgra = vec![0u8; px_count * 4];
    for i in 0..px_count {
        bgra[i * 4] = rgba[i * 4 + 2];
        bgra[i * 4 + 1] = rgba[i * 4 + 1];
        bgra[i * 4 + 2] = rgba[i * 4];
        bgra[i * 4 + 3] = rgba[i * 4 + 3];
    }
    let mask = vec![0xFFu8; (px_count + 7) / 8];
    unsafe {
        CreateIcon(
            None,
            size as i32,
            size as i32,
            1,
            32,
            mask.as_ptr(),
            bgra.as_ptr(),
        )
        .unwrap_or(HICON(null_mut()))
    }
}

fn copy_to_clipboard(text: &str) {
    let wide: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
    let bytes = wide.len() * std::mem::size_of::<u16>();
    unsafe {
        if OpenClipboard(None).is_err() {
            return;
        }
        let _ = EmptyClipboard();
        if let Ok(hmem) = GlobalAlloc(GMEM_MOVEABLE, bytes) {
            let ptr = GlobalLock(hmem) as *mut u16;
            if !ptr.is_null() {
                std::ptr::copy_nonoverlapping(wide.as_ptr(), ptr, wide.len());
                let _ = GlobalUnlock(hmem);
                // CF_UNICODETEXT = 13
                let _ = SetClipboardData(13, Some(HANDLE(hmem.0)));
            }
        }
        let _ = CloseClipboard();
    }
}
