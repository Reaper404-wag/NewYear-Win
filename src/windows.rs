use crate::draw::{Canvas, Damage, Visibility, snow};
use crate::settings::Effects;
use crate::startup;
use crate::snow::{Ledge, Obstacle, Pointer, Rect, Scene};
use std::cell::{Cell, RefCell};
use std::ffi::c_void;
use std::io;
use std::mem::{size_of, zeroed};
use std::path::PathBuf;
use std::ptr::{null, null_mut};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed};
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::{Dwm::*, Gdi::*};
use windows_sys::Win32::System::{LibraryLoader::*, ProcessStatus::*, Threading::*};
use windows_sys::Win32::UI::Accessibility::{HWINEVENTHOOK, SetWinEventHook, UnhookWinEvent};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    INPUT, INPUT_MOUSE, INPUT_0, MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP, MOUSEINPUT, SendInput,
};
use windows_sys::Win32::UI::{HiDpi::*, Shell::*, WindowsAndMessaging::*};
use windows_sys::core::BOOL;

const GEOMETRY_TICK: Duration = Duration::from_micros(33_333);
const FIND_WINDOWS: Duration = Duration::from_millis(360);
const FRAME_RATES: [u32;3] = [30,60,120];
const CLICK_MARKER: usize = 0x44534e57;
const TRAY: u32 = WM_APP+1;
const OPEN_MENU: u32 = WM_APP+2;
const PAUSE: u32 = 1;
const CLEAR: u32 = 2;
const PLOW: u32 = 3;
const QUIT: u32 = 4;
const TOGGLE_TRACKS: u32 = 5;
const TOGGLE_GUSTS: u32 = 6;
const TOGGLE_GARLANDS: u32 = 7;
const TOGGLE_THROWS: u32 = 8;
const TOGGLE_STARTUP: u32 = 9;
const TRACKS_BIT: u32 = 1;
const GUSTS_BIT: u32 = 2;
const GARLANDS_BIT: u32 = 4;
const THROWS_BIT: u32 = 8;

static COMMAND: AtomicU32 = AtomicU32::new(0);
static RELOAD_DISPLAY: AtomicBool = AtomicBool::new(false);
static TASKBAR_CREATED: AtomicU32 = AtomicU32::new(0);
static RELOAD_TRAY: AtomicBool = AtomicBool::new(false);
static BUTTON: AtomicBool = AtomicBool::new(false);
static GRAB_PRESS: AtomicBool = AtomicBool::new(false);
static GRAB_RELEASE: AtomicBool = AtomicBool::new(false);
static PAUSED: AtomicBool = AtomicBool::new(false);
static GEOMETRY_DIRTY: AtomicBool = AtomicBool::new(true);
static FRAME_RATE: AtomicU32 = AtomicU32::new(30);
static EFFECT_FLAGS: AtomicU32 = AtomicU32::new(TRACKS_BIT|GUSTS_BIT|GARLANDS_BIT|THROWS_BIT);

thread_local! {
    static HANDLES: RefCell<Vec<Rect>> = const { RefCell::new(Vec::new()) };
    static BLOCKERS: RefCell<Vec<Obstacle>> = const { RefCell::new(Vec::new()) };
    static MOUSE_START: Cell<Option<POINT>> = const { Cell::new(None) };
    static PENDING_CLICK: Cell<Option<POINT>> = const { Cell::new(None) };
    static IS_DRAG: Cell<bool> = const { Cell::new(false) };
}

fn wide(s: &str) -> Vec<u16> { s.encode_utf16().chain([0]).collect() }
fn rect(r: RECT) -> Rect { Rect::new(r.left,r.top,r.right,r.bottom) }
fn win_rect(r: Rect) -> RECT { RECT {left:r.x0,top:r.y0,right:r.x1,bottom:r.y1} }

unsafe extern "system" fn wnd_proc(hwnd: HWND,message: u32,w: WPARAM,l: LPARAM) -> LRESULT {
    if message==TASKBAR_CREATED.load(Relaxed) && message!=0 {
        RELOAD_TRAY.store(true,Relaxed);
        return 0;
    }
    match message {
        WM_CLOSE => { COMMAND.store(QUIT,Relaxed); 0 }
        WM_DISPLAYCHANGE => { RELOAD_DISPLAY.store(true,Relaxed); 0 }
        WM_MOUSEACTIVATE => MA_NOACTIVATE as LRESULT,
        OPEN_MENU => { unsafe { menu(hwnd); } 0 }
        TRAY => {
            if l as u32==WM_RBUTTONUP || l as u32==WM_LBUTTONUP {
                unsafe { menu(hwnd); }
            }
            0
        }
        _ => unsafe { DefWindowProcW(hwnd,message,w,l) },
    }
}

unsafe fn menu(hwnd: HWND) {
    unsafe {
        let menu = CreatePopupMenu();
        if menu.is_null() { return; }
        let label = if PAUSED.load(Relaxed) { "Продолжить снегопад" } else { "Приостановить снегопад" };
        AppendMenuW(menu,MF_STRING,PAUSE as usize,wide(label).as_ptr());
        AppendMenuW(menu,MF_STRING,CLEAR as usize,wide("Убрать снег").as_ptr());
        AppendMenuW(menu,MF_STRING,PLOW as usize,wide("Вызвать снегоочиститель").as_ptr());
        let rates = CreatePopupMenu();
        if !rates.is_null() {
            for rate in FRAME_RATES {
                let selected = if FRAME_RATE.load(Relaxed)==rate {MF_CHECKED} else {MF_UNCHECKED};
                AppendMenuW(rates,MF_STRING|selected,rate as usize,wide(&format!("{rate} FPS")).as_ptr());
            }
            if AppendMenuW(menu,MF_POPUP,rates as usize,wide("Частота кадров").as_ptr())==0 {
                DestroyMenu(rates);
            }
        }
        let effects = CreatePopupMenu();
        if !effects.is_null() {
            let enabled = EFFECT_FLAGS.load(Relaxed);
            for (id,bit,text) in [
                (TOGGLE_TRACKS,TRACKS_BIT,"Следы на снегу"),
                (TOGGLE_GUSTS,GUSTS_BIT,"Порывы ветра"),
                (TOGGLE_GARLANDS,GARLANDS_BIT,"Гирлянды снеговиков"),
                (TOGGLE_THROWS,THROWS_BIT,"Броски снежков"),
            ] {
                let check = if enabled&bit!=0 {MF_CHECKED} else {MF_UNCHECKED};
                AppendMenuW(effects,MF_STRING|check,id as usize,wide(text).as_ptr());
            }
            if AppendMenuW(menu,MF_POPUP,effects as usize,wide("Настройки эффектов").as_ptr())==0 {
                DestroyMenu(effects);
            }
        }
        let startup_check = if startup::enabled() {MF_CHECKED} else {MF_UNCHECKED};
        AppendMenuW(menu,MF_STRING|startup_check,TOGGLE_STARTUP as usize,
                    wide("Запускать вместе с Windows").as_ptr());
        AppendMenuW(menu,MF_SEPARATOR,0,null());
        AppendMenuW(menu,MF_STRING,QUIT as usize,wide("Выход").as_ptr());
        let mut point: POINT = zeroed();
        GetCursorPos(&mut point);
        SetForegroundWindow(hwnd);
        let command = TrackPopupMenu(menu,TPM_RETURNCMD|TPM_RIGHTBUTTON,point.x,point.y,0,hwnd,null());
        PostMessageW(hwnd,WM_NULL,0,0);
        DestroyMenu(menu);
        if command>0 { COMMAND.store(command as u32,Relaxed); }
    }
}

unsafe extern "system" fn mouse_hook(code: i32,msg: WPARAM,data: LPARAM) -> LRESULT {
    if code>=0 {
        let event = unsafe { &*(data as *const MSLLHOOKSTRUCT) };
        if event.dwExtraInfo==CLICK_MARKER {
            return unsafe { CallNextHookEx(null_mut(),code,msg,data) };
        }
        match msg as u32 {
            WM_MOUSEMOVE if BUTTON.load(Relaxed) => {
                if MOUSE_START.with(|start|start.get().is_some_and(|p|
                    (p.x-event.pt.x).abs()>4 || (p.y-event.pt.y).abs()>4
                )) { IS_DRAG.with(|flag|flag.set(true)); }
            }
            WM_LBUTTONUP if BUTTON.swap(false,Relaxed) => {
                GRAB_RELEASE.store(true,Relaxed);
                let at_start = MOUSE_START.with(|start|start.replace(None).is_some_and(|p|
                    (p.x-event.pt.x).abs()<=4 && (p.y-event.pt.y).abs()<=4
                ));
                if at_start && !IS_DRAG.with(|flag|flag.replace(false))
                    && unsafe { is_desktop_point(event.pt) }
                {
                    PENDING_CLICK.with(|pending|pending.set(Some(event.pt)));
                }
                return 1;
            }
            WM_LBUTTONDOWN if !PAUSED.load(Relaxed) => {
                let point = event.pt;
                let hit = HANDLES.with(|areas| areas.try_borrow().is_ok_and(|areas|
                    areas.iter().any(|area|area.contains(point.x,point.y))));
                if hit && unsafe { is_desktop_point(point) } {
                    MOUSE_START.with(|start|start.set(Some(point)));
                    IS_DRAG.with(|flag|flag.set(false));
                    BUTTON.store(true,Relaxed);
                    GRAB_PRESS.store(true,Relaxed);
                    return 1;
                }
            }
            _ => {}
        }
    }
    unsafe { CallNextHookEx(null_mut(),code,msg,data) }
}

fn replay_click() {
    let input = |flags| INPUT {
        r#type:INPUT_MOUSE,
        Anonymous:INPUT_0 { mi:MOUSEINPUT{
            dx:0,dy:0,mouseData:0,dwFlags:flags,time:0,dwExtraInfo:CLICK_MARKER,
        }},
    };
    let events = [input(MOUSEEVENTF_LEFTDOWN),input(MOUSEEVENTF_LEFTUP)];
    unsafe { SendInput(events.len() as u32,events.as_ptr(),size_of::<INPUT>() as i32); }
}

fn passive_overlay(styles: u32) -> bool {
    let nonactivating_tool = WS_EX_TOOLWINDOW|WS_EX_NOACTIVATE;
    styles&WS_EX_LAYERED!=0
        && (styles&WS_EX_TRANSPARENT!=0 || styles&nonactivating_tool==nonactivating_tool)
}

unsafe extern "system" fn geometry_changed(
    _hook: HWINEVENTHOOK,_event: u32,hwnd: HWND,object: i32,child: i32,_thread: u32,_time: u32,
) {
    if object==OBJID_WINDOW && child==0 && !hwnd.is_null()
        && unsafe { GetAncestor(hwnd,GA_ROOT)==hwnd && IsWindowVisible(hwnd)!=0 }
    {
        GEOMETRY_DIRTY.store(true,Relaxed);
    }
}

unsafe fn is_desktop_point(point: POINT) -> bool {
    if BLOCKERS.with(|windows|windows.try_borrow().is_ok_and(|windows|
        windows.iter().any(|r|r.contains(point.x,point.y))
    )) { return false; }
    unsafe {
        let window = WindowFromPoint(point);
        if window.is_null() { return true; }
        let root = GetAncestor(window,GA_ROOT);
        let mut buffer = [0;64];
        let len = GetClassNameW(root,&mut buffer[0],buffer.len() as i32).max(0) as usize;
        passive_overlay(GetWindowLongW(root,GWL_EXSTYLE) as u32)
            || ["Progman","WorkerW","DesktopSnowOverlay"].iter()
            .any(|value| buffer[..len].iter().copied().eq(value.encode_utf16()))
            || BLOCKERS.with(|windows|windows.try_borrow().is_ok_and(|windows|
                windows.iter().any(|o|o.id==root as usize && o.rect.contains(point.x,point.y)
                    && !o.contains(point.x,point.y))
            ))
    }
}

struct Tray {
    owner: HWND,
    image: HICON,
    data: NOTIFYICONDATAW,
}

impl Tray {
    unsafe fn new(owner: HWND) -> Self {
        unsafe {
            let image = snow_icon();
            let mut data: NOTIFYICONDATAW = zeroed();
            data.cbSize = size_of::<NOTIFYICONDATAW>() as u32;
            data.hWnd = owner;
            data.uID = 1;
            data.uFlags = NIF_MESSAGE|NIF_TIP|NIF_ICON;
            data.uCallbackMessage = TRAY;
            data.hIcon = image;
            let text = wide("Desktop Snow · Снег на рабочем столе");
            data.szTip[..text.len()].copy_from_slice(&text);
            Self {owner,image,data}
        }
    }

    fn add(&self) -> bool { unsafe { Shell_NotifyIconW(NIM_ADD,&self.data)!=0 } }
}

impl Drop for Tray {
    fn drop(&mut self) {
        unsafe {
            Shell_NotifyIconW(NIM_DELETE,&self.data);
            if !self.image.is_null() { DestroyIcon(self.image); }
            DestroyWindow(self.owner);
        }
    }
}

unsafe fn snow_icon() -> HICON {
    unsafe {
        let mut bitmap: BITMAPINFO = zeroed();
        bitmap.bmiHeader = bitmap_header(32,32);
        let mut pixels = null_mut();
        let color = CreateDIBSection(null_mut(),&bitmap,DIB_RGB_COLORS,&mut pixels,null_mut(),0);
        if color.is_null() { return null_mut(); }
        let mut damage = Damage::new(32,32);
        let visibility = Visibility::new(32,32);
        let memory = std::slice::from_raw_parts_mut(pixels.cast(),1024);
        memory.fill(0);
        let mut art = Canvas {pixels:memory,damage:&mut damage,visibility:&visibility};
        art.oval(16.0,16.0,15.2,15.2,[25,47,70],250);
        art.oval(15.7,14.7,13.3,13.3,[35,68,93],246);
        for i in 0..6 {
            let angle = i as f32*std::f32::consts::TAU/6.0;
            let (s,c) = angle.sin_cos();
            art.line((16.0,16.0),(16.0+c*10.8,16.0+s*10.8),1.85,[226,249,255],255);
            let end = (16.0+c*7.7,16.0+s*7.7);
            for side in [-1.0,1.0] {
                let (sb,cb) = (angle+side*0.83).sin_cos();
                art.line(end,(end.0-cb*3.7,end.1-sb*3.7),1.5,[173,225,249],255);
            }
        }
        let mask_bits = [0u32;32];
        let mask = CreateBitmap(32,32,1,1,mask_bits.as_ptr().cast());
        let result = if mask.is_null() { null_mut() } else {
            let info = ICONINFO {fIcon:1,xHotspot:0,yHotspot:0,hbmMask:mask,hbmColor:color};
            let result = CreateIconIndirect(&info);
            DeleteObject(mask);
            result
        };
        DeleteObject(color);
        result
    }
}

fn bitmap_header(width: i32,height: i32) -> BITMAPINFOHEADER {
    BITMAPINFOHEADER {
        biSize:size_of::<BITMAPINFOHEADER>() as u32,biWidth:width,biHeight:-height,
        biPlanes:1,biBitCount:32,biCompression:BI_RGB,biSizeImage:0,
        biXPelsPerMeter:0,biYPelsPerMeter:0,biClrUsed:0,biClrImportant:0,
    }
}

struct Surface {
    window: HWND,
    dc: HDC,
    image: HBITMAP,
    old: HGDIOBJ,
    bits: *mut u32,
    count: usize,
    shown: bool,
}

impl Surface {
    fn new(bounds: Rect,instance: HINSTANCE) -> io::Result<Self> {
        unsafe {
            let window = CreateWindowExW(
                WS_EX_LAYERED|WS_EX_TRANSPARENT|WS_EX_NOACTIVATE|WS_EX_TOOLWINDOW|WS_EX_TOPMOST,
                wide("DesktopSnowOverlay").as_ptr(),null(),WS_POPUP,bounds.x0,bounds.y0,
                bounds.width(),bounds.height(),null_mut(),null_mut(),instance,null(),
            );
            if window.is_null() { return Err(io::Error::last_os_error()); }
            let mut surface = Self {
                window,dc:null_mut(),image:null_mut(),old:null_mut(),bits:null_mut(),
                count:(bounds.width()*bounds.height()) as usize,shown:false,
            };
            surface.dc = CreateCompatibleDC(null_mut());
            if surface.dc.is_null() { return Err(io::Error::last_os_error()); }
            let mut bitmap: BITMAPINFO = zeroed();
            bitmap.bmiHeader = bitmap_header(bounds.width(),bounds.height());
            let mut pixels: *mut c_void = null_mut();
            surface.image = CreateDIBSection(surface.dc,&bitmap,DIB_RGB_COLORS,&mut pixels,null_mut(),0);
            if surface.image.is_null() || pixels.is_null() { return Err(io::Error::last_os_error()); }
            surface.old = SelectObject(surface.dc,surface.image);
            if surface.old.is_null() { return Err(io::Error::last_os_error()); }
            surface.bits = pixels.cast();
            surface.pixels().fill(0);
            Ok(surface)
        }
    }

    fn pixels(&mut self) -> &mut [u32] {
        // The DIB allocation lives as long as self, and this borrow excludes presenting.
        unsafe { std::slice::from_raw_parts_mut(self.bits,self.count) }
    }

    fn present(&mut self,bounds: Rect,dirty: Rect) -> io::Result<()> {
        let position = POINT{x:bounds.x0,y:bounds.y0};
        let source = POINT{x:0,y:0};
        let size = SIZE{cx:bounds.width(),cy:bounds.height()};
        let blend = BLENDFUNCTION{BlendOp:AC_SRC_OVER as u8,BlendFlags:0,
                                 SourceConstantAlpha:255,AlphaFormat:AC_SRC_ALPHA as u8};
        let dirty = win_rect(dirty);
        let update = UPDATELAYEREDWINDOWINFO{
            cbSize:size_of::<UPDATELAYEREDWINDOWINFO>() as u32,hdcDst:null_mut(),
            pptDst:&position,psize:&size,hdcSrc:self.dc,pptSrc:&source,crKey:0,pblend:&blend,
            dwFlags:ULW_ALPHA,prcDirty:if self.shown {&dirty} else {null()},
        };
        unsafe {
            if UpdateLayeredWindowIndirect(self.window,&update)==0 { return Err(io::Error::last_os_error()); }
            if !self.shown {
                SetWindowPos(self.window,HWND_TOPMOST,0,0,0,0,
                             SWP_NOACTIVATE|SWP_NOMOVE|SWP_NOSIZE|SWP_SHOWWINDOW);
                self.shown = true;
            }
        }
        Ok(())
    }
}

impl Drop for Surface {
    fn drop(&mut self) {
        unsafe {
            if !self.old.is_null() { SelectObject(self.dc,self.old); }
            if !self.image.is_null() { DeleteObject(self.image); }
            if !self.dc.is_null() { DeleteDC(self.dc); }
            DestroyWindow(self.window);
        }
    }
}

struct Monitor {
    bounds: Rect,
    scene: Scene,
    visibility: Visibility,
    damage: Damage,
    surface: Option<Surface>,
    applied: Option<Instant>,
    local_windows: Vec<Obstacle>,
}

impl Monitor {
    fn new(bounds: Rect, effects: Effects) -> Self {
        let mut scene = Scene::new(bounds.width(),bounds.height(),
                                   (bounds.x0 as i64 as u64).rotate_left(21)^bounds.y0 as i64 as u64^71497);
        scene.seed_flakes();
        scene.set_effects(effects);
        Self { bounds,scene,visibility:Visibility::new(bounds.width(),bounds.height()),
               damage:Damage::new(bounds.width(),bounds.height()),surface:None,applied:None,
               local_windows:Vec::new() }
    }

    fn layout(&mut self, windows: &[Obstacle], now: Instant, elapsed: f32) {
        self.local_windows.clear();
        self.local_windows.extend(windows.iter().filter_map(|o| {
            let intersection = self.bounds.intersect(o.rect);
            intersection.valid().then(||o.offset(-self.bounds.x0,-self.bounds.y0))
        }));
        if self.scene.update_layout(&self.local_windows,elapsed) {
            self.visibility.update(self.bounds.width(),&self.scene.obstacles);
        }
        if self.visibility.open_pixels<=24 {
            if self.applied.is_none_or(|last|last+Duration::from_secs(2)<now) { self.hide(); }
        }
    }

    fn hide(&mut self) {
        if self.surface.take().is_some() {
            self.damage = Damage::new(self.bounds.width(),self.bounds.height());
        }
    }

    fn draw(&mut self,instance: HINSTANCE,now: Instant) -> io::Result<()> {
        if self.visibility.open_pixels<=24 {
            // Clear immediately, then release the bitmap if the monitor remains covered.
            if let Some(surface) = self.surface.as_mut() {
                self.damage.begin(surface.pixels());
                if let Some(dirty) = self.damage.changed() { surface.present(self.bounds,dirty)?; }
            }
            return Ok(());
        }
        if self.surface.is_none() { self.surface = Some(Surface::new(self.bounds,instance)?); }
        let surface = self.surface.as_mut().expect("surface created");
        let pixels = surface.pixels();
        self.damage.begin(pixels);
        let mut canvas = Canvas{pixels,damage:&mut self.damage,visibility:&self.visibility};
        snow(&mut canvas,&self.scene);
        if let Some(dirty) = self.damage.changed() {
            surface.present(self.bounds,dirty)?;
            self.applied = Some(now);
        }
        Ok(())
    }
}

unsafe extern "system" fn enum_monitor(handle: HMONITOR,_dc: HDC,_rect: *mut RECT,data: LPARAM) -> BOOL {
    unsafe {
        let targets = &mut *(data as *mut Vec<Rect>);
        let mut info: MONITORINFO = zeroed();
        info.cbSize = size_of::<MONITORINFO>() as u32;
        if GetMonitorInfoW(handle,&mut info)!=0 {
            let bounds = rect(info.rcMonitor);
            if bounds.valid() { targets.push(bounds); }
        }
    }
    1
}

fn monitors() -> Vec<Rect> {
    let mut list = Vec::new();
    unsafe { EnumDisplayMonitors(null_mut(),null(),Some(enum_monitor),(&mut list as *mut Vec<Rect>) as LPARAM); }
    list
}

fn snapped(hwnd: HWND) -> bool {
    type IsArranged = unsafe extern "system" fn(HWND) -> BOOL;
    static IS_ARRANGED: OnceLock<Option<IsArranged>> = OnceLock::new();
    let api = IS_ARRANGED.get_or_init(|| unsafe {
        let user = GetModuleHandleW(wide("user32.dll").as_ptr());
        GetProcAddress(user,c"IsWindowArranged".as_ptr().cast())
            .map(|symbol|std::mem::transmute::<unsafe extern "system" fn() -> isize,IsArranged>(symbol))
    });
    api.is_some_and(|is_arranged|unsafe { is_arranged(hwnd)!=0 })
}

fn corner_radius(hwnd: HWND,styles: u32) -> i32 {
    unsafe {
        if styles&WS_EX_LAYERED!=0 || IsZoomed(hwnd)!=0 || snapped(hwnd) { return 0; }
        let mut preference = DWMWCP_DEFAULT;
        if DwmGetWindowAttribute(hwnd,DWMWA_WINDOW_CORNER_PREFERENCE as u32,
                                 (&mut preference as *mut DWM_WINDOW_CORNER_PREFERENCE).cast(),
                                 size_of::<DWM_WINDOW_CORNER_PREFERENCE>() as u32)<0
        { return 0; }
        let radius = match preference {
            DWMWCP_ROUND => 8,
            DWMWCP_ROUNDSMALL => 4,
            DWMWCP_DEFAULT => {
                let frame = GetWindowLongW(hwnd,GWL_STYLE) as u32;
                if frame&WS_THICKFRAME==0 && frame&WS_CAPTION!=WS_CAPTION { return 0; }
                8
            }
            _ => return 0,
        };
        let dpi = match GetDpiForWindow(hwnd) {0=>96,value=>value};
        ((radius*dpi+48)/96) as i32
    }
}

unsafe extern "system" fn enum_window(hwnd: HWND,data: LPARAM) -> BOOL {
    unsafe {
        let windows = &mut *(data as *mut Vec<Obstacle>);
        if windows.len()>=64 { return 0; }
        if IsWindowVisible(hwnd)==0 || IsIconic(hwnd)!=0 { return 1; }
        let mut buffer = [0;96];
        let count = GetClassNameW(hwnd,buffer.as_mut_ptr(),buffer.len() as i32).max(0) as usize;
        let name = &buffer[..count];
        let matches = |s: &str|name.iter().copied().eq(s.encode_utf16());
        if ["Progman","WorkerW","DesktopSnowHost","DesktopSnowOverlay"].into_iter().any(matches) { return 1; }
        let taskbar = matches("Shell_TrayWnd") || matches("Shell_SecondaryTrayWnd");
        let styles = GetWindowLongW(hwnd,GWL_EXSTYLE) as u32;
        if !taskbar && passive_overlay(styles) { return 1; }
        let mut cloaked = 0u32;
        DwmGetWindowAttribute(hwnd,DWMWA_CLOAKED as u32,(&mut cloaked as *mut u32).cast(),4);
        if cloaked!=0 { return 1; }
        let mut frame: RECT = zeroed();
        if DwmGetWindowAttribute(hwnd,DWMWA_EXTENDED_FRAME_BOUNDS as u32,
                                 (&mut frame as *mut RECT).cast(),size_of::<RECT>() as u32)<0
            && GetWindowRect(hwnd,&mut frame)==0 { return 1; }
        let r = rect(frame);
        if r.width()<12 || r.height()<12 { return 1; }
        let kind = if taskbar {Ledge::Taskbar} else {Ledge::Window};
        let radius = if taskbar {0} else {corner_radius(hwnd,styles)};
        windows.push(Obstacle::new(hwnd as usize,r,kind).rounded(radius));
    }
    1
}

fn update_hot_areas(monitors: &[Monitor]) {
    HANDLES.with(|areas| {
        let mut areas = areas.borrow_mut();
        areas.clear();
        for monitor in monitors {
            let scene = &monitor.scene;
            if monitor.visibility.open_pixels<=24 { continue; }
            let origin = monitor.bounds;
            for bank in &scene.banks {
                for i in bank.exposed_indices() {
                    let height = bank.levels[i];
                    if height>0.8 && bank.exposed(i) {
                        let x = bank.x(i) as i32;
                        let top = bank.top(x as f32).round() as i32;
                        areas.push(Rect::new(x-3,top-height.ceil() as i32-15,x+3,top+1)
                                         .offset(origin.x0,origin.y0));
                    }
                }
            }
            for stack in scene.stacks.iter().filter(|s|s.count<3 && !s.held) {
                for (x,y,r) in stack.circles() {
                    let r = r+5.0;
                    areas.push(Rect::new((x-r) as i32,(y-r) as i32,(x+r) as i32,(y+r) as i32)
                                     .offset(origin.x0,origin.y0));
                }
            }
        }
    });
}

fn screen_pair(monitors: &mut [Monitor],from: usize,to: usize) -> (&mut Monitor,&mut Monitor) {
    if from<to {
        let (left,right) = monitors.split_at_mut(to);
        (&mut left[from],&mut right[0])
    } else {
        let (left,right) = monitors.split_at_mut(from);
        (&mut right[0],&mut left[to])
    }
}

fn transfer_ledges(monitors: &mut [Monitor],windows: &[Obstacle]) {
    if monitors.len()<2 { return; }
    for window in windows.iter().filter(|w|w.kind==Ledge::Window) {
        let ledge_on = |m: &Monitor| {
            window.rect.y0>=m.bounds.y0+2 && window.rect.y0<m.bounds.y1
                && window.rect.x0<m.bounds.x1 && window.rect.x1>m.bounds.x0
        };
        let Some(from) = monitors.iter().position(|m| !ledge_on(m)
            && m.scene.banks.iter().any(|b|b.id==window.id)) else { continue; };
        let Some(to) = monitors.iter().position(ledge_on) else { continue; };
        let (from,to) = screen_pair(monitors,from,to);
        from.scene.transfer_bank_to(
            &mut to.scene,window.id,from.bounds.x0-to.bounds.x0,from.bounds.y0-to.bounds.y0,
        );
    }
}

pub fn show_error(message: &str) {
    unsafe { MessageBoxW(null_mut(),wide(message).as_ptr(),wide("Desktop Snow").as_ptr(),MB_OK|MB_ICONERROR); }
}

fn cpu_seconds() -> f64 {
    unsafe {
        let (mut created,mut exited,mut kernel,mut user) = (zeroed(),zeroed(),zeroed(),zeroed());
        GetProcessTimes(GetCurrentProcess(),&mut created,&mut exited,&mut kernel,&mut user);
        let ticks = |value: FILETIME| ((value.dwHighDateTime as u64)<<32)|value.dwLowDateTime as u64;
        (ticks(kernel)+ticks(user)) as f64/10_000_000.0
    }
}

fn memory() -> (usize,usize) {
    unsafe {
        let mut counters: PROCESS_MEMORY_COUNTERS_EX = zeroed();
        let cb = size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32;
        counters.cb = cb;
        GetProcessMemoryInfo(GetCurrentProcess(),(&mut counters as *mut PROCESS_MEMORY_COUNTERS_EX).cast(),cb);
        (counters.WorkingSetSize,counters.PrivateUsage)
    }
}

struct FrameTimer(HANDLE);

impl FrameTimer {
    fn new() -> Self {
        Self(unsafe { CreateWaitableTimerExW(null(),null(),CREATE_WAITABLE_TIMER_HIGH_RESOLUTION,TIMER_ALL_ACCESS) })
    }

    fn wait_until(&self, deadline: Instant) {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() { return; }
        unsafe {
            let due = -(remaining.as_nanos().div_ceil(100) as i64).max(1);
            if !self.0.is_null() && SetWaitableTimer(self.0,&due,0,None,null(),0)!=0 {
                MsgWaitForMultipleObjectsEx(1,&self.0,INFINITE,QS_ALLINPUT,MWMO_INPUTAVAILABLE);
            } else {
                let millis = remaining.as_micros().div_ceil(1000).max(1) as u32;
                MsgWaitForMultipleObjectsEx(0,null(),millis,QS_ALLINPUT,MWMO_INPUTAVAILABLE);
            }
        }
    }
}

impl Drop for FrameTimer {
    fn drop(&mut self) {
        if !self.0.is_null() { unsafe { CloseHandle(self.0); } }
    }
}

pub fn run(report: Option<PathBuf>, initial_fps: u32) -> io::Result<()> {
    if !FRAME_RATES.contains(&initial_fps) {
        return Err(io::Error::other("Choose 30, 60 or 120 FPS"));
    }
    FRAME_RATE.store(initial_fps,Relaxed);
    let startup_launch = std::env::args_os().any(|arg|arg=="--startup");
    let mut effects = if report.is_some() { Effects::default() } else { Effects::load() };
    update_effect_flags(effects);
    unsafe {
        SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let instance = GetModuleHandleW(null());
        let host_name = wide("DesktopSnowHost");
        let overlay_name = wide("DesktopSnowOverlay");
        let title = wide("Desktop Snow");
        // A separate host for the tray keeps it available when all overlay surfaces are released.
        let existing = FindWindowW(host_name.as_ptr(),title.as_ptr());
        if !existing.is_null() {
            if report.is_some() { return Err(io::Error::other("Desktop Snow is already running")); }
            if !startup_launch { PostMessageW(existing,OPEN_MENU,0,0); }
            return Ok(());
        }
        for name in [&host_name,&overlay_name] {
            let class = WNDCLASSW {
                lpfnWndProc:Some(wnd_proc),hInstance:instance,lpszClassName:name.as_ptr(),..zeroed()
            };
            if RegisterClassW(&class)==0 { return Err(io::Error::last_os_error()); }
        }
        let hwnd = CreateWindowExW(WS_EX_TOOLWINDOW,host_name.as_ptr(),title.as_ptr(),WS_POPUP,
                                  0,0,0,0,null_mut(),null_mut(),instance,null());
        if hwnd.is_null() { return Err(io::Error::last_os_error()); }
        let tray = Tray::new(hwnd);
        let mut tray_visible = tray.add();
        RELOAD_TRAY.store(!tray_visible,Relaxed);
        TASKBAR_CREATED.store(RegisterWindowMessageW(wide("TaskbarCreated").as_ptr()),Relaxed);
        let hook = SetWindowsHookExW(WH_MOUSE_LL,Some(mouse_hook),instance,0);
        if hook.is_null() && report.is_none() && !startup_launch {
            return Err(io::Error::last_os_error());
        }
        struct Hook(HHOOK);
        impl Drop for Hook {
            fn drop(&mut self) { if !self.0.is_null() { unsafe { UnhookWindowsHookEx(self.0); } } }
        }
        let mut hook = Hook(hook);
        let geometry_hook = SetWinEventHook(
            EVENT_OBJECT_LOCATIONCHANGE,EVENT_OBJECT_LOCATIONCHANGE,null_mut(),Some(geometry_changed),
            0,0,WINEVENT_OUTOFCONTEXT|WINEVENT_SKIPOWNPROCESS,
        );
        struct GeometryHook(HWINEVENTHOOK);
        impl Drop for GeometryHook {
            fn drop(&mut self) { if !self.0.is_null() { unsafe { UnhookWinEvent(self.0); } } }
        }
        let _geometry_hook = GeometryHook(geometry_hook);
        let ticker = FrameTimer::new();
        let mut tick = Duration::from_secs_f64(1.0/initial_fps as f64);
        let mut renderers: Vec<_> = monitors().into_iter().map(|bounds|Monitor::new(bounds,effects)).collect();
        if renderers.is_empty() { return Err(io::Error::other("Windows did not report any displays")); }
        let start = Instant::now();
        let mut screens_at = start;
        let mut last_layout = start;
        let mut event_layouts = 0usize;
        let mut frame_at = start;
        let mut hot_areas_at = start;
        let mut last = start;
        let mut previous: POINT = zeroed();
        GetCursorPos(&mut previous);
        let mut grab_monitor: Option<usize> = None;
        let mut windows: Vec<Obstacle> = Vec::with_capacity(64);
        let mut durations = Vec::with_capacity(if report.is_some() {1200} else {0});
        let mut cpu_start = cpu_seconds();
        let mut measured_from = start;
        let mut max_surfaces = 0;
        let mut max_bytes = 0;
        let mut max_windows = 0;
        let mut rounded_windows = 0;
        let mut last_tray_retry = start;
        let mut last_hook_retry = start;

        loop {
            let mut message: MSG = zeroed();
            while PeekMessageW(&mut message,null_mut(),0,0,PM_REMOVE)!=0 {
                if message.message==WM_QUIT { COMMAND.store(QUIT,Relaxed); break; }
                TranslateMessage(&message);
                DispatchMessageW(&message);
            }
            let now = Instant::now();
            if let Some(click) = PENDING_CLICK.with(|pending|pending.replace(None)) {
                let mut point: POINT = zeroed();
                if GetCursorPos(&mut point)!=0
                    && (point.x-click.x).abs()<=4 && (point.y-click.y).abs()<=4
                    && is_desktop_point(point)
                {
                    replay_click();
                }
            }
            if RELOAD_TRAY.load(Relaxed) && last_tray_retry+Duration::from_millis(750)<=now {
                tray_visible = tray.add();
                RELOAD_TRAY.store(!tray_visible,Relaxed);
                last_tray_retry = now;
            }
            if startup_launch && hook.0.is_null() && last_hook_retry+Duration::from_secs(2)<=now {
                hook.0 = SetWindowsHookExW(WH_MOUSE_LL,Some(mouse_hook),instance,0);
                last_hook_retry = now;
            }
            match COMMAND.swap(0,Relaxed) {
                QUIT => break,
                PAUSE => {
                    let paused = !PAUSED.load(Relaxed);
                    PAUSED.store(paused,Relaxed);
                    if paused {
                        HANDLES.with(|areas|areas.borrow_mut().clear());
                        for screen in &mut renderers {
                            screen.scene.step(0.001,Pointer::default());
                            screen.hide();
                        }
                        grab_monitor = None;
                    }
                    last = now;
                    frame_at = now;
                    hot_areas_at = now;
                }
                CLEAR => { for screen in &mut renderers { screen.scene.clear(); } }
                PLOW => { for screen in &mut renderers { screen.scene.plow_now(); } }
                command @ (TOGGLE_TRACKS|TOGGLE_GUSTS|TOGGLE_GARLANDS|TOGGLE_THROWS) => {
                    let setting = match command {
                        TOGGLE_TRACKS => &mut effects.tracks,
                        TOGGLE_GUSTS => &mut effects.gusts,
                        TOGGLE_GARLANDS => &mut effects.garlands,
                        _ => &mut effects.throws,
                    };
                    *setting = !*setting;
                    update_effect_flags(effects);
                    for screen in &mut renderers { screen.scene.set_effects(effects); }
                    if report.is_none() && let Err(error) = effects.save() {
                        show_error(&format!("Не удалось сохранить настройки эффектов. {error}"));
                    }
                    frame_at = now;
                }
                TOGGLE_STARTUP => {
                    let changed = if startup::enabled() {startup::disable()} else {startup::enable().map(|_|())};
                    if let Err(error) = changed {
                        show_error(&format!("Не удалось изменить автозапуск. {error}"));
                    }
                }
                rate if FRAME_RATES.contains(&rate) => {
                    FRAME_RATE.store(rate,Relaxed);
                    tick = Duration::from_secs_f64(1.0/rate as f64);
                    frame_at = now;
                }
                _ => {}
            }
            if RELOAD_DISPLAY.swap(false,Relaxed) {
                let mut old = std::mem::take(&mut renderers);
                renderers = monitors().into_iter().map(|bounds|
                    old.iter().position(|m|m.bounds==bounds).map_or_else(
                        ||Monitor::new(bounds,effects),|index|old.swap_remove(index))
                ).collect();
                grab_monitor = None;
                screens_at = now;
            }
            let paused = PAUSED.load(Relaxed);
            let event_layout = !paused && now>=last_layout+GEOMETRY_TICK && GEOMETRY_DIRTY.swap(false,Relaxed);
            if !paused && (now>=screens_at || event_layout) {
                windows.clear();
                EnumWindows(Some(enum_window),(&mut windows as *mut Vec<Obstacle>) as LPARAM);
                BLOCKERS.with(|blockers| {
                    let mut blockers = blockers.borrow_mut();
                    blockers.clear();
                    blockers.extend_from_slice(&windows);
                });
                transfer_ledges(&mut renderers,&windows);
                let elapsed = (now-last_layout).as_secs_f32();
                for monitor in &mut renderers { monitor.layout(&windows,now,elapsed); }
                max_windows = max_windows.max(windows.len());
                if report.is_some() {
                    rounded_windows = rounded_windows.max(windows.iter().filter(|o|
                        o.top(o.rect.x0 as f32)>o.rect.y0 as f32
                    ).count());
                }
                screens_at = now+FIND_WINDOWS;
                last_layout = now;
                event_layouts += usize::from(event_layout);
            }
            if report.is_some() && start.elapsed()>=Duration::from_secs(12) {
                let (working,private) = memory();
                durations.sort_unstable_by(f64::total_cmp);
                let count = durations.len();
                let average = durations.iter().sum::<f64>()/count.max(1) as f64;
                let p95 = durations.get(count*95/100).copied().unwrap_or(0.0);
                let elapsed = measured_from.elapsed().as_secs_f64();
                let cpu = 100.0*(cpu_seconds()-cpu_start)/elapsed.max(0.001);
                let formats: Vec<_> = renderers.iter().map(|s|format!("{}x{}",s.bounds.width(),s.bounds.height())).collect();
                let checked = format!(
                    concat!(
                        "displays={}\ntray={}\nmouse_hook={}\nwindows_seen={}\npeak_active_surfaces={}\n",
                        "geometry_hook={}\ngeometry_event_updates={}\n",
                        "rounded_windows={}\ntarget_fps={}\n",
                        "peak_dib_mib={:.2}\nframes={}\nrender_fps={:.2}\nframe_mean_ms={:.3}\nframe_p95_ms={:.3}\n",
                        "cpu_one_logical_core_pct={:.2}\nworking_set_mib={:.2}\nprivate_mib={:.2}\n",
                    ),
                    formats.join(","),tray_visible,!hook.0.is_null(),max_windows,max_surfaces,
                    !geometry_hook.is_null(),event_layouts,
                    rounded_windows,initial_fps,
                    max_bytes as f64/1_048_576.0,count,count as f64/elapsed,average,p95,cpu,
                    working as f64/1_048_576.0,private as f64/1_048_576.0,
                );
                std::fs::write(report.as_ref().expect("report path"),checked)?;
                break;
            }
            if !paused && now>=frame_at {
                let dt = (now-last).as_secs_f32().clamp(0.001,0.07);
                last = now;
                let interval = if renderers.iter().any(|screen|screen.visibility.open_pixels>24) {
                    tick
                } else { FIND_WINDOWS };
                frame_at += interval;
                if frame_at<now { frame_at = now+interval; }
                let mut pointer: POINT = zeroed();
                let pointer_ok = GetCursorPos(&mut pointer)!=0;
                let dx = if pointer_ok {pointer.x-previous.x} else {0};
                let dy = if pointer_ok {pointer.y-previous.y} else {0};
                if pointer_ok { previous = pointer; } else { pointer = previous; }
                let down = BUTTON.load(Relaxed);
                let press = GRAB_PRESS.swap(false,Relaxed);
                let release = GRAB_RELEASE.swap(false,Relaxed);
                if press {
                    grab_monitor = renderers.iter().position(|m|m.bounds.contains(pointer.x,pointer.y));
                }
                if (down || release) && let Some(from) = grab_monitor
                    && let Some(to) = renderers.iter().position(|m|m.bounds.contains(pointer.x,pointer.y))
                    && from!=to
                {
                    let (origin,destination) = screen_pair(&mut renderers,from,to);
                    if origin.scene.transfer_grab_to(
                        &mut destination.scene,origin.bounds.x0-destination.bounds.x0,
                        origin.bounds.y0-destination.bounds.y0,
                    ) { grab_monitor = Some(to); }
                }
                for (i,monitor) in renderers.iter_mut().enumerate() {
                    let x = (pointer.x-monitor.bounds.x0) as f32;
                    let y = (pointer.y-monitor.bounds.y0) as f32;
                    let visible = pointer_ok && monitor.scene.at_desktop(x,y);
                    let owner = grab_monitor==Some(i);
                    let pointer = Pointer {
                        x,y,dx:dx as f32,dy:dy as f32,visible,down:down&&owner,
                        press:press&&owner,release:release&&owner,
                    };
                    if monitor.visibility.open_pixels>24 {
                        monitor.scene.step(dt,pointer);
                    } else if owner {
                        monitor.scene.gesture(pointer,dt);
                    }
                    monitor.draw(instance,now)?;
                }
                if release || !down { grab_monitor = None; }
                if now>=hot_areas_at {
                    update_hot_areas(&renderers);
                    hot_areas_at = now+GEOMETRY_TICK;
                }
                if report.is_some() {
                    if now-start<Duration::from_secs(2) {
                        cpu_start = cpu_seconds();
                        measured_from = now;
                    } else {
                        durations.push(now.elapsed().as_secs_f64()*1000.0);
                    }
                    let mut surfaces = 0;
                    let mut bytes = 0;
                    for m in &renderers {
                        if let Some(surface) = &m.surface { surfaces += 1; bytes += surface.count*4; }
                    }
                    max_surfaces = max_surfaces.max(surfaces);
                    max_bytes = max_bytes.max(bytes);
                }
            }
            if paused {
                MsgWaitForMultipleObjectsEx(0,null(),200,QS_ALLINPUT,MWMO_INPUTAVAILABLE);
            } else {
                ticker.wait_until(frame_at);
            }
        }
    }
    Ok(())
}

fn update_effect_flags(effects: Effects) {
    let flags = u32::from(effects.tracks)*TRACKS_BIT | u32::from(effects.gusts)*GUSTS_BIT
        | u32::from(effects.garlands)*GARLANDS_BIT | u32::from(effects.throws)*THROWS_BIT;
    EFFECT_FLAGS.store(flags,Relaxed);
}
