//! Tudo que fala direto com o Windows: mouse, toque de dois dedos, cursor,
//! janelas transparentes (que deixam o clique passar), painel, atalhos e a
//! limpeza de emergência (soltar o botão e devolver o cursor sempre).

use std::cell::RefCell;
use std::sync::atomic::{AtomicBool, Ordering};

use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::Console::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::{DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext};
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::Input::Pointer::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{BOOL, PCWSTR, w};

use crate::gestures::{MouseOut, P2, TouchOut};

static LEFT_DOWN: AtomicBool = AtomicBool::new(false);
static CURSOR_HIDDEN: AtomicBool = AtomicBool::new(false);
static SHUTTING_DOWN: AtomicBool = AtomicBool::new(false);
pub static QUIT: AtomicBool = AtomicBool::new(false);

fn hinstance() -> HINSTANCE {
    unsafe { HINSTANCE(GetModuleHandleW(None).map(|m| m.0).unwrap_or(std::ptr::null_mut())) }
}

pub fn dpi_aware() {
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
}

pub fn screen_size() -> (i32, i32) {
    unsafe { (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN)) }
}

pub fn double_click_time() -> f64 {
    unsafe { GetDoubleClickTime() as f64 / 1000.0 }
}

pub fn minimize_console() {
    unsafe {
        let h = GetConsoleWindow();
        if !h.is_invalid() {
            let _ = ShowWindow(h, SW_MINIMIZE);
        }
    }
}

pub fn restore_console() {
    unsafe {
        let h = GetConsoleWindow();
        if !h.is_invalid() {
            let _ = ShowWindow(h, SW_RESTORE);
        }
    }
}

fn send_mouse(flags: MOUSE_EVENT_FLAGS, data: i32) {
    let input = INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 { mi: MOUSEINPUT { dx: 0, dy: 0, mouseData: data as u32, dwFlags: flags, time: 0, dwExtraInfo: 0 } },
    };
    unsafe {
        SendInput(&[input], std::mem::size_of::<INPUT>() as i32);
    }
}

pub struct WinMouse;

impl MouseOut for WinMouse {
    fn move_to(&mut self, x: i32, y: i32) {
        unsafe {
            let _ = SetCursorPos(x, y);
        }
    }
    fn left_down(&mut self) {
        if !LEFT_DOWN.swap(true, Ordering::SeqCst) {
            send_mouse(MOUSEEVENTF_LEFTDOWN, 0);
        }
    }
    fn left_up(&mut self) {
        if LEFT_DOWN.swap(false, Ordering::SeqCst) {
            send_mouse(MOUSEEVENTF_LEFTUP, 0);
        }
    }
    fn right_click(&mut self) {
        send_mouse(MOUSEEVENTF_RIGHTDOWN, 0);
        send_mouse(MOUSEEVENTF_RIGHTUP, 0);
    }
    fn wheel(&mut self, amount: i32) {
        send_mouse(MOUSEEVENTF_WHEEL, amount);
    }
    fn left_is_down(&self) -> bool {
        LEFT_DOWN.load(Ordering::SeqCst)
    }
}

/// Não mexe no mouse: só mostra no console o que faria (--sem-mouse).
pub struct DryMouse {
    down: bool,
}

impl DryMouse {
    pub fn new() -> Self {
        DryMouse { down: false }
    }
}

impl MouseOut for DryMouse {
    fn move_to(&mut self, _x: i32, _y: i32) {}
    fn left_down(&mut self) {
        if !self.down {
            self.down = true;
            println!("[sem-mouse] botão esquerdo APERTADO");
        }
    }
    fn left_up(&mut self) {
        if self.down {
            self.down = false;
            println!("[sem-mouse] botão esquerdo SOLTO");
        }
    }
    fn right_click(&mut self) {
        println!("[sem-mouse] clique DIREITO");
    }
    fn wheel(&mut self, amount: i32) {
        println!("[sem-mouse] rolagem {amount:+}");
    }
    fn left_is_down(&self) -> bool {
        self.down
    }
}

/// Simula uma tela de toque com dois dedos (um por mão): navegadores, Fotos,
/// Mapas e PDFs fazem zoom e giram.
pub struct WinTouch {
    pub ok: bool,
    active: bool,
    last: [P2; 2],
}

impl WinTouch {
    pub fn new() -> Self {
        let ok = unsafe { InitializeTouchInjection(2, TOUCH_FEEDBACK_NONE).is_ok() };
        WinTouch { ok, active: false, last: [(0.0, 0.0); 2] }
    }

    fn send(&mut self, pts: Option<[P2; 2]>, flags: POINTER_FLAGS) -> bool {
        if let Some(p) = pts {
            self.last = p;
        }
        let mut contacts = [POINTER_TOUCH_INFO::default(); 2];
        for (i, c) in contacts.iter_mut().enumerate() {
            let (x, y) = (self.last[i].0.round() as i32, self.last[i].1.round() as i32);
            c.pointerInfo.pointerType = PT_TOUCH;
            c.pointerInfo.pointerId = i as u32;
            c.pointerInfo.pointerFlags = flags;
            c.pointerInfo.ptPixelLocation = POINT { x, y };
            c.touchMask = TOUCH_MASK_CONTACTAREA | TOUCH_MASK_ORIENTATION | TOUCH_MASK_PRESSURE;
            c.rcContact = RECT { left: x - 4, top: y - 4, right: x + 4, bottom: y + 4 };
            c.orientation = 90;
            c.pressure = 32000;
        }
        unsafe { InjectTouchInput(&contacts).is_ok() }
    }
}

impl TouchOut for WinTouch {
    fn down(&mut self, pts: [P2; 2]) -> bool {
        self.active = self.send(Some(pts), POINTER_FLAG_DOWN | POINTER_FLAG_INRANGE | POINTER_FLAG_INCONTACT);
        self.active
    }
    fn move_to(&mut self, pts: [P2; 2]) {
        if self.active {
            self.send(Some(pts), POINTER_FLAG_UPDATE | POINTER_FLAG_INRANGE | POINTER_FLAG_INCONTACT);
        }
    }
    fn up(&mut self) {
        if self.active {
            self.send(None, POINTER_FLAG_UP);
            self.active = false;
        }
    }
}

/// Toque de mentira (--sem-mouse).
pub struct DryTouch;

impl TouchOut for DryTouch {
    fn down(&mut self, pts: [P2; 2]) -> bool {
        println!("[sem-mouse] toque com 2 dedos em ({:.0},{:.0}) e ({:.0},{:.0})", pts[0].0, pts[0].1, pts[1].0, pts[1].1);
        true
    }
    fn move_to(&mut self, _pts: [P2; 2]) {}
    fn up(&mut self) {
        println!("[sem-mouse] toque terminado");
    }
}

const SYSTEM_CURSORS: [u32; 16] = [32512, 32513, 32514, 32515, 32516, 32642, 32643, 32644, 32645, 32646, 32648, 32649, 32650, 32651, 32671, 32672];

/// Devolve o cursor normal (recarrega o esquema do usuário).
pub fn restore_cursors() {
    unsafe {
        let _ = SystemParametersInfoW(SPI_SETCURSORS, 0, None, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0));
    }
    CURSOR_HIDDEN.store(false, Ordering::SeqCst);
}

/// Troca a setinha por um cursor invisível enquanto a mão está na tela.
pub struct CursorHider {
    blank: Option<HCURSOR>,
    pub hidden: bool,
}

impl CursorHider {
    pub fn new() -> Self {
        let (w, h) = unsafe { (GetSystemMetrics(SM_CXCURSOR).max(32), GetSystemMetrics(SM_CYCURSOR).max(32)) };
        let n = (w * h / 8) as usize;
        let and_mask = vec![0xFFu8; n]; // 1 = transparente
        let xor_mask = vec![0u8; n];
        let blank = unsafe { CreateCursor(Some(hinstance()), 0, 0, w, h, and_mask.as_ptr() as _, xor_mask.as_ptr() as _).ok() };
        CursorHider { blank, hidden: false }
    }

    pub fn set_hidden(&mut self, hide: bool) {
        if hide == self.hidden || SHUTTING_DOWN.load(Ordering::SeqCst) {
            return;
        }
        if hide {
            let Some(blank) = self.blank else { return };
            for id in SYSTEM_CURSORS {
                unsafe {
                    if let Ok(copy) = CopyImage(HANDLE(blank.0), IMAGE_CURSOR, 0, 0, IMAGE_FLAGS(0)) {
                        if SetSystemCursor(HCURSOR(copy.0), SYSTEM_CURSOR_ID(id)).is_err() {
                            let _ = DestroyCursor(HCURSOR(copy.0));
                        }
                    }
                }
            }
            CURSOR_HIDDEN.store(true, Ordering::SeqCst);
        } else {
            restore_cursors();
        }
        self.hidden = hide;
    }
}

impl Drop for CursorHider {
    fn drop(&mut self) {
        restore_cursors();
        if let Some(b) = self.blank.take() {
            unsafe {
                let _ = DestroyCursor(b);
            }
        }
    }
}

/// Solta o botão e devolve o cursor. Pode ser chamada de qualquer thread.
pub fn emergency_restore() {
    SHUTTING_DOWN.store(true, Ordering::SeqCst);
    if LEFT_DOWN.swap(false, Ordering::SeqCst) {
        send_mouse(MOUSEEVENTF_LEFTUP, 0);
    }
    restore_cursors();
}

unsafe extern "system" fn console_handler(ctrl: u32) -> BOOL {
    if ctrl == CTRL_C_EVENT || ctrl == CTRL_BREAK_EVENT {
        QUIT.store(true, Ordering::SeqCst); // fecha com calma pelo laço principal
        return BOOL(1);
    }
    emergency_restore(); // janela do console fechada, logoff ou desligamento
    BOOL(0)
}

pub fn install_safety_nets() {
    unsafe {
        let _ = SetConsoleCtrlHandler(Some(console_handler), true);
    }
    let prev = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        emergency_restore();
        restore_console();
        prev(info);
    }));
}

#[derive(Debug, Clone)]
pub enum UiEvent {
    Hotkey(i32),
    Click(i32, i32),
    Char(char),
    Key(u32),
    Close,
}

thread_local! {
    static EVENTS: RefCell<Vec<UiEvent>> = const { RefCell::new(Vec::new()) };
    static PANEL_IMAGE: RefCell<(Vec<u8>, i32, i32)> = const { RefCell::new((Vec::new(), 0, 0)) };
}

fn push(ev: UiEvent) {
    EVENTS.with(|e| e.borrow_mut().push(ev));
}

pub fn take_events() -> Vec<UiEvent> {
    EVENTS.with(|e| std::mem::take(&mut *e.borrow_mut()))
}

/// Espera um quadro novo (ou uma mensagem do Windows) e processa as mensagens.
pub fn wait_and_pump(event: HANDLE, timeout_ms: u32) {
    unsafe {
        MsgWaitForMultipleObjects(Some(&[event]), false, timeout_ms, QS_ALLINPUT);
        let mut msg = MSG::default();
        while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}

unsafe extern "system" fn overlay_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
}

unsafe extern "system" fn panel_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_HOTKEY => {
            push(UiEvent::Hotkey(wp.0 as i32));
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            let (x, y) = ((lp.0 & 0xffff) as i16 as i32, ((lp.0 >> 16) & 0xffff) as i16 as i32);
            push(UiEvent::Click(x, y));
            LRESULT(0)
        }
        WM_CHAR => {
            if let Some(c) = char::from_u32(wp.0 as u32) {
                push(UiEvent::Char(c));
            }
            LRESULT(0)
        }
        WM_KEYDOWN => {
            push(UiEvent::Key(wp.0 as u32));
            unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
        }
        WM_CLOSE => {
            push(UiEvent::Close);
            LRESULT(0)
        }
        WM_ERASEBKGND => LRESULT(1),
        WM_PAINT => {
            unsafe {
                let mut ps = PAINTSTRUCT::default();
                let hdc = BeginPaint(hwnd, &mut ps);
                PANEL_IMAGE.with(|img| {
                    let (buf, w, h) = &*img.borrow();
                    if *w > 0 && buf.len() == (*w * *h * 4) as usize {
                        let bmi = bitmap_info(*w, *h);
                        SetDIBitsToDevice(hdc, 0, 0, *w as u32, *h as u32, 0, 0, 0, *h as u32, buf.as_ptr() as _, &bmi, DIB_RGB_COLORS);
                    }
                });
                let _ = EndPaint(hwnd, &ps);
            }
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wp, lp) },
    }
}

fn bitmap_info(w: i32, h: i32) -> BITMAPINFO {
    BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: w,
            biHeight: -h, // de cima para baixo
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    }
}

fn register_class(name: PCWSTR, proc_: WNDPROC, cursor: bool) {
    unsafe {
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: proc_,
            hInstance: hinstance(),
            lpszClassName: name,
            hCursor: if cursor { LoadCursorW(None, IDC_ARROW).unwrap_or_default() } else { HCURSOR::default() },
            ..Default::default()
        };
        RegisterClassExW(&wc); // se já existir, tudo bem
    }
}

/// Janela sem borda, por cima de tudo, com transparência por pixel, que deixa
/// os cliques passarem. Desenhe em `buf()` (BGRA pré-multiplicado) e mostre
/// com `present()`.
pub struct Layered {
    pub hwnd: HWND,
    screen_dc: HDC,
    mem_dc: HDC,
    bmp: HBITMAP,
    old: HGDIOBJ,
    bits: *mut u8,
    pub w: i32,
    pub h: i32,
    visible: bool,
}

impl Layered {
    pub fn new(w: i32, h: i32, title: &str) -> Result<Self, String> {
        register_class(w!("MaoMouseOverlay"), Some(overlay_proc), false);
        let title: Vec<u16> = title.encode_utf16().chain(Some(0)).collect();
        unsafe {
            let ex = WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE;
            let hwnd = CreateWindowExW(ex, w!("MaoMouseOverlay"), PCWSTR(title.as_ptr()), WS_POPUP, 0, 0, w, h, None, None,
                                       Some(hinstance()), None)
                .map_err(|e| format!("janela: {e}"))?;
            let screen_dc = GetDC(None);
            let mem_dc = CreateCompatibleDC(Some(screen_dc));
            let bmi = bitmap_info(w, h);
            let mut bits = std::ptr::null_mut();
            let bmp = CreateDIBSection(Some(mem_dc), &bmi, DIB_RGB_COLORS, &mut bits, None, 0).map_err(|e| format!("imagem: {e}"))?;
            let old = SelectObject(mem_dc, HGDIOBJ(bmp.0));
            std::ptr::write_bytes(bits as *mut u8, 0, (w * h * 4) as usize);
            Ok(Layered { hwnd, screen_dc, mem_dc, bmp, old, bits: bits as *mut u8, w, h, visible: false })
        }
    }

    pub fn buf(&mut self) -> &mut [u8] {
        unsafe {
            let _ = GdiFlush();
            std::slice::from_raw_parts_mut(self.bits, (self.w * self.h * 4) as usize)
        }
    }

    /// Mostra o conteúdo em (x, y). `size` usa só um pedaço do canto superior esquerdo.
    pub fn present(&mut self, x: i32, y: i32, alpha: u8, size: Option<(i32, i32)>) {
        let (w, h) = size.unwrap_or((self.w, self.h));
        let blend = BLENDFUNCTION { BlendOp: AC_SRC_OVER as u8, BlendFlags: 0, SourceConstantAlpha: alpha, AlphaFormat: AC_SRC_ALPHA as u8 };
        unsafe {
            let _ = UpdateLayeredWindow(self.hwnd, Some(self.screen_dc), Some(&POINT { x, y }), Some(&SIZE { cx: w, cy: h }),
                                        Some(self.mem_dc), Some(&POINT { x: 0, y: 0 }), COLORREF(0), Some(&blend), ULW_ALPHA);
            if !self.visible {
                let _ = ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
                self.visible = true;
            }
        }
    }

    pub fn hide(&mut self) {
        if self.visible {
            unsafe {
                let _ = ShowWindow(self.hwnd, SW_HIDE);
            }
            self.visible = false;
        }
    }

    pub fn keep_on_top(&self) {
        if self.visible {
            unsafe {
                let _ = SetWindowPos(self.hwnd, Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
            }
        }
    }
}

impl Drop for Layered {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.mem_dc, self.old);
            let _ = DeleteObject(HGDIOBJ(self.bmp.0));
            let _ = DeleteDC(self.mem_dc);
            ReleaseDC(None, self.screen_dc);
            let _ = DestroyWindow(self.hwnd);
        }
    }
}

/// Janela normal com a imagem da câmera, botões e atalhos (clicável pela mão).
pub struct Panel {
    pub hwnd: HWND,
    pub w: i32,
    pub h: i32,
    pub shown: bool,
}

impl Panel {
    pub fn new(w: i32, h: i32) -> Result<Self, String> {
        register_class(w!("MaoMousePainel"), Some(panel_proc), true);
        let (sw, sh) = screen_size();
        let style = WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX;
        let ex = WS_EX_TOPMOST;
        let mut rc = RECT { left: 0, top: 0, right: w, bottom: h };
        unsafe {
            let _ = AdjustWindowRectEx(&mut rc, style, false, ex);
            let (ww, wh) = (rc.right - rc.left, rc.bottom - rc.top);
            let hwnd = CreateWindowExW(ex, w!("MaoMousePainel"), w!("Mão Mouse"), style, sw - ww - 16, sh - wh - 64, ww, wh,
                                       None, None, Some(hinstance()), None)
                .map_err(|e| format!("painel: {e}"))?;
            let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            Ok(Panel { hwnd, w, h, shown: true })
        }
    }

    pub fn set_image(&self, buf: Vec<u8>) {
        PANEL_IMAGE.with(|img| *img.borrow_mut() = (buf, self.w, self.h));
        unsafe {
            let _ = InvalidateRect(Some(self.hwnd), None, false);
        }
    }

    pub fn show(&mut self, show: bool) {
        unsafe {
            let _ = ShowWindow(self.hwnd, if show { SW_SHOWNOACTIVATE } else { SW_HIDE });
        }
        self.shown = show;
    }

    /// Registra os atalhos globais; devolve os que outro programa já usa.
    pub fn register_hotkeys(&self, keys: &[(i32, u32, &str)]) -> Vec<String> {
        let mut failed = vec![];
        for &(id, vk, name) in keys {
            let mods = if name.starts_with("Shift") { MOD_SHIFT.0 } else { 0 } | MOD_NOREPEAT.0;
            if unsafe { RegisterHotKey(Some(self.hwnd), id, HOT_KEY_MODIFIERS(mods), vk) }.is_err() {
                failed.push(name.to_string());
            }
        }
        failed
    }
}

impl Drop for Panel {
    fn drop(&mut self) {
        unsafe {
            let _ = DestroyWindow(self.hwnd);
        }
    }
}

pub const VK_F6_: u32 = VK_F6.0 as u32;
pub const VK_F7_: u32 = VK_F7.0 as u32;
pub const VK_F8_: u32 = VK_F8.0 as u32;
pub const VK_F9_: u32 = VK_F9.0 as u32;
pub const VK_ESCAPE_: u32 = VK_ESCAPE.0 as u32;
