// 一次性实验：假游戏像 EVE 一样吞掉输入法消息、不给光标；驱动端看各输入法的候选窗在哪、跨进程的 WM_IME_CONTROL 是否有效。
#![allow(clippy::undocumented_unsafe_blocks)]
use std::collections::BTreeMap;
use std::ffi::c_void;
use std::process::Command;
use std::thread::sleep;
use std::time::Duration;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Dwm::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::Com::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::*;
use windows::Win32::UI::HiDpi::*;
use windows::Win32::UI::Input::Ime::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::TextServices::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::*;

const ACT: u32 = WM_APP + 1; // 激活命令行里指定的输入法
const OPEN: u32 = WM_APP + 2; // 打开输入法、设为本族语模式
const DUMP: u32 = WM_APP + 3; // 打印输入法上下文里的位置
const CLASS: PCWSTR = w!("trinityWindow");

fn profiles() -> Vec<TF_INPUTPROCESSORPROFILE> {
    unsafe {
        let mgr: ITfInputProcessorProfileMgr = CoCreateInstance(&CLSID_TF_InputProcessorProfiles, None, CLSCTX_INPROC_SERVER).unwrap();
        let e = mgr.EnumProfiles(0).unwrap();
        let mut v = vec![];
        loop {
            let mut p = [TF_INPUTPROCESSORPROFILE::default()];
            let mut n = 0;
            if e.Next(&mut p, &mut n).is_err() || n == 0 { break; }
            if p[0].dwProfileType == TF_PROFILETYPE_INPUTPROCESSOR && p[0].catid == GUID_TFCAT_TIP_KEYBOARD { v.push(p[0]); }
        }
        v
    }
}
fn describe(p: &TF_INPUTPROCESSORPROFILE) -> String {
    unsafe {
        let x: ITfInputProcessorProfiles = CoCreateInstance(&CLSID_TF_InputProcessorProfiles, None, CLSCTX_INPROC_SERVER).unwrap();
        x.GetLanguageProfileDescription(&p.clsid, p.langid, &p.guidProfile).map(|b| b.to_string()).unwrap_or_default()
    }
}
fn key_of(p: &TF_INPUTPROCESSORPROFILE) -> String { format!("{:x}:{:?}:{:?}", p.langid, p.clsid, p.guidProfile) }
fn activate() {
    unsafe {
        let want = std::env::args().nth(2).unwrap_or_default();
        let Some(p) = profiles().into_iter().find(|p| key_of(p) == want) else { println!("[game] no profile {want}"); return };
        let mgr: ITfInputProcessorProfileMgr = CoCreateInstance(&CLSID_TF_InputProcessorProfiles, None, CLSCTX_INPROC_SERVER).unwrap();
        let r = mgr.ActivateProfile(TF_PROFILETYPE_INPUTPROCESSOR, p.langid, &p.clsid, &p.guidProfile, HKL::default(),
            TF_IPPMF_FORPROCESS | TF_IPPMF_DONTCARECURRENTINPUTLANGUAGE | TF_IPPMF_ENABLEPROFILE);
        println!("[game] activate {want} {:?} hkl={:?}", r, GetKeyboardLayout(0));
    }
}
extern "system" fn wndproc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        match m {
            // EVE：全部吞掉
            WM_IME_SETCONTEXT => { println!("[game] SETCONTEXT {} {:x}", w.0, l.0); return LRESULT(0); }
            WM_IME_STARTCOMPOSITION | WM_IME_ENDCOMPOSITION | WM_IME_COMPOSITION => {
                if m == WM_IME_COMPOSITION { let c = ImmGetContext(h); let mut b = [0u16; 128];
                    let n = ImmGetCompositionStringW(c, GCS_COMPSTR, Some(b.as_mut_ptr() as *mut c_void), 256);
                    println!("[game] COMP {:?}", String::from_utf16_lossy(&b[..(n.max(0) as usize) / 2])); let _ = ImmReleaseContext(h, c); }
                else { println!("[game] msg {m:x}"); }
                return LRESULT(0);
            }
            WM_IME_NOTIFY => println!("[game] NOTIFY {:x} {:x}", w.0, l.0),
            WM_CHAR => println!("[game] CHAR {:?}", char::from_u32(w.0 as u32)),
            ACT => { activate(); return LRESULT(1); }
            OPEN => { let c = ImmGetContext(h); let a = ImmSetOpenStatus(c, true);
                let f = if l.0 == 0x11 { IME_CMODE_NATIVE | IME_CMODE_FULLSHAPE | IME_CMODE_ROMAN } else { IME_CMODE_NATIVE };
                let b = ImmSetConversionStatus(c, f, IME_SMODE_PHRASEPREDICT);
                println!("[game] open {a:?} {b:?}"); let _ = ImmReleaseContext(h, c); return LRESULT(1); }
            DUMP => { let c = ImmGetContext(h); let mut f = COMPOSITIONFORM::default(); let _ = ImmGetCompositionWindow(c, &mut f);
                let mut k = CANDIDATEFORM::default(); let _ = ImmGetCandidateWindow(c, 0, &mut k);
                println!("[game] compform style={:x} pt={},{} cand style={:x} pt={},{} rc={:?}", f.dwStyle, f.ptCurrentPos.x, f.ptCurrentPos.y, k.dwStyle, k.ptCurrentPos.x, k.ptCurrentPos.y, k.rcArea);
                let _ = ImmReleaseContext(h, c); return LRESULT(1); }
            WM_DESTROY => { PostQuitMessage(0); return LRESULT(0); }
            _ => {}
        }
        DefWindowProcW(h, m, w, l)
    }
}
fn game() {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let inst = GetModuleHandleW(None).unwrap();
        let wc = WNDCLASSW { lpfnWndProc: Some(wndproc), hInstance: inst.into(), lpszClassName: CLASS, hbrBackground: HBRUSH(6 as _), ..Default::default() };
        RegisterClassW(&wc);
        let h = CreateWindowExW(Default::default(), CLASS, w!("EVE - test"), WS_OVERLAPPEDWINDOW | WS_VISIBLE, 60, 40, 900, 600, None, None, Some(inst.into()), None).unwrap();
        let _ = SetForegroundWindow(h);
        let mut m = MSG::default();
        while GetMessageW(&mut m, None, 0, 0).0 > 0 { let _ = TranslateMessage(&m); DispatchMessageW(&m); }
    }
}
fn proc_name(pid: u32) -> String {
    unsafe {
        let Ok(p) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else { return "?".into() };
        let mut b = [0u16; 512]; let mut n = 512;
        let r = QueryFullProcessImageNameW(p, PROCESS_NAME_WIN32, PWSTR(b.as_mut_ptr()), &mut n); let _ = CloseHandle(p);
        if r.is_err() { return "?".into() }
        String::from_utf16_lossy(&b[..n as usize]).rsplit('\\').next().unwrap().to_string()
    }
}
type Snap = BTreeMap<usize, (String, String, [i32; 4], String)>;
/// 可见（未被 DWM 隐藏）的顶层窗口。另沿 FindWindowEx 走一遍，EnumWindows 看不到沉浸式窗口。
fn snap() -> Snap {
    unsafe {
        let mut out = Snap::new();
        let mut h = HWND::default();
        while let Ok(n) = FindWindowExW(None, Some(h), None, None) {
            if n.is_invalid() { break; }
            h = n;
            if !IsWindowVisible(h).as_bool() { continue; }
            let mut cl = 0u32; let _ = DwmGetWindowAttribute(h, DWMWA_CLOAKED, &mut cl as *mut _ as *mut c_void, 4);
            if cl != 0 { continue; }
            let mut r = RECT::default(); let _ = GetWindowRect(h, &mut r);
            if r.right <= r.left || r.bottom <= r.top { continue; }
            let mut b = [0u16; 200]; let n = GetClassNameW(h, &mut b); let c = String::from_utf16_lossy(&b[..n as usize]);
            let n = GetWindowTextW(h, &mut b); let t = String::from_utf16_lossy(&b[..n as usize]);
            let mut pid = 0; GetWindowThreadProcessId(h, Some(&mut pid));
            out.insert(h.0 as usize, (c, proc_name(pid), [r.left, r.top, r.right, r.bottom], t));
        }
        out
    }
}
fn diff(tag: &str, a: &Snap, b: &Snap) {
    for (h, x) in b { match a.get(h) { None => println!("  {tag} + {h:x} {x:?}"), Some(y) if y.2 != x.2 => println!("  {tag} ~ {h:x} {x:?} from {:?}", y.2), _ => {} } }
}
fn key(vk: u16, ext: bool) {
    unsafe {
        let sc = MapVirtualKeyW(vk as u32, MAPVK_VK_TO_VSC) as u16;
        for up in [false, true] {
            let mut f = if up { KEYEVENTF_KEYUP } else { KEYBD_EVENT_FLAGS(0) }; if ext { f |= KEYEVENTF_EXTENDEDKEY; }
            let i = INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: VIRTUAL_KEY(vk), wScan: sc, dwFlags: f, ..Default::default() } } };
            SendInput(&[i], size_of::<INPUT>() as i32); sleep(Duration::from_millis(40));
        }
    }
}
fn shot(name: &str) {
    let s = format!("Add-Type -AssemblyName System.Windows.Forms,System.Drawing;$b=[System.Windows.Forms.Screen]::PrimaryScreen.Bounds;$m=New-Object Drawing.Bitmap $b.Width,$b.Height;[Drawing.Graphics]::FromImage($m).CopyFromScreen(0,0,0,0,$m.Size);$m.Save('out/{name}.png')");
    let _ = Command::new("powershell").args(["-NoProfile", "-Command", &s]).status();
}
fn send(h: HWND, m: u32, w: usize, l: isize) -> (isize, usize) {
    unsafe { let mut r = 0usize; let ok = SendMessageTimeoutW(h, m, WPARAM(w), LPARAM(l), SMTO_ABORTIFHUNG, 3000, Some(&mut r)); (ok.0, r) }
}
/// what: 1 只设组字位置，2 只设候选位置，3 都设。(x, y) 是单击点，矩形按正式版的间距算。
fn place(ime: HWND, x: i32, y: i32, what: u32) {
    let near_bottom = unsafe { let mut o = POINT::default(); let _ = ClientToScreen(FindWindowW(CLASS, None).unwrap(), &mut o); y + o.y + 98 > GetSystemMetrics(SM_CYSCREEN) - 48 - 8 };
    let cy = if near_bottom { y - 153 } else { y + 10 };
    let c = COMPOSITIONFORM { dwStyle: CFS_POINT | CFS_FORCE_POSITION, ptCurrentPos: POINT { x: x - 16, y: cy }, rcArea: RECT::default() };
    let k = CANDIDATEFORM { dwIndex: 0, dwStyle: CFS_EXCLUDE, ptCurrentPos: POINT { x: x - 16, y: if near_bottom { cy } else { y + 26 } }, rcArea: if near_bottom { RECT { left: x - 16, top: cy - 20, right: x + 184, bottom: cy } } else { RECT { left: x - 16, top: y - 65, right: x + 184, bottom: y + 26 } } };
    let r1 = if what & 1 != 0 { send(ime, WM_IME_CONTROL, 0x0C, &c as *const _ as isize) } else { (0, 0) };
    let r2 = if what & 2 != 0 { send(ime, WM_IME_CONTROL, 0x08, &k as *const _ as isize) } else { (0, 0) };
    // 读回：跨进程的 GET 能不能用
    let mut gc = COMPOSITIONFORM::default(); let g1 = send(ime, WM_IME_CONTROL, 0x0B, &mut gc as *mut _ as isize);
    let mut gk = CANDIDATEFORM::default(); let g2 = send(ime, WM_IME_CONTROL, 0x07, &mut gk as *mut _ as isize);
    println!("  place {x},{y} set {r1:?} {r2:?} get {g1:?} {},{} {g2:?} {},{} {:?}", gc.ptCurrentPos.x, gc.ptCurrentPos.y, gk.ptCurrentPos.x, gk.ptCurrentPos.y, gk.rcArea);
}
fn drive() {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        std::fs::create_dir_all("out").unwrap();
        let ps = profiles();
        for (i, p) in ps.iter().enumerate() { println!("profile {i} lang={:x} {:?} {} flags={:x}", p.langid, p.clsid, describe(p), p.dwFlags); }
        let filter: Vec<String> = std::env::args().nth(1).unwrap_or_default().split(',').filter(|x| !x.is_empty()).map(|x| x.to_lowercase()).collect();
        for (i, p) in ps.iter().enumerate() {
            let name = describe(p); let lang = p.langid & 0x3ff;
            if ![4, 0x11, 0x12].contains(&lang) { continue; }
            if !filter.is_empty() && !filter.iter().any(|f| name.to_lowercase().contains(f)) { continue; }
            let n: String = name.chars().filter(|c| c.is_alphanumeric()).collect();
            for mode in ["bottom"] {
                println!("=== {i} {name} {:x} mode={mode}", p.langid);
                let mut child = Command::new(std::env::current_exe().unwrap()).args(["game", &key_of(p)]).spawn().unwrap();
                sleep(Duration::from_millis(1200));
                let Ok(h) = FindWindowW(CLASS, None) else { println!("no window"); continue };
                let _ = SetForegroundWindow(h); sleep(Duration::from_millis(300));
                send(h, ACT, 0, 0); sleep(Duration::from_millis(1200));
                send(h, OPEN, 0, lang as isize); sleep(Duration::from_millis(400));
                let ime = ImmGetDefaultIMEWnd(h);
                let mut o = POINT::default(); let _ = ClientToScreen(h, &mut o);
                println!("  fg={} ime={ime:?} client origin {},{}", GetForegroundWindow() == h, o.x, o.y);
                if GetForegroundWindow() != h { println!("  not foreground, skip"); let _ = child.kill(); continue; }
                println!("  ctx {:?}", send(ime, WM_IME_SETCONTEXT, 1, 0x0F));
                let sh = GetSystemMetrics(SM_CYSCREEN);
                let (px, py) = if mode == "bottom" { (400, sh - o.y - 60) } else { (400, 200) };
                println!("  anchor on screen {},{}", px + o.x, py + o.y);
                place(ime, px, py, match mode { "comp" => 1, "cand" => 2, _ => 3 });
                let a = snap();
                let keys: &[u8] = match (lang, p.langid) { (0x11, _) => b"NIHONGO", (0x12, _) => b"GKS", (_, 0x404) => b"SU3CL3", _ => b"NIHAO" };
                // 每个键之后都看一次：候选窗有没有回到角落
                let mut last = a.clone();
                for k in keys { key(*k as u16, false);
                    if mode == "resend" { println!("  key resend"); send(ime, WM_IME_SETCONTEXT, 1, 0x0F); place(ime, px, py, 3); }
                    for _ in 0..12 { sleep(Duration::from_millis(12)); let n = snap(); diff("key", &last, &n); last = n; } }
                match lang { 0x11 => { key(VK_SPACE.0, false); sleep(Duration::from_millis(400)); key(VK_SPACE.0, false); } 0x12 => key(VK_HANJA.0, true), _ if p.langid == 0x404 => key(VK_DOWN.0, true), _ => {} }
                sleep(Duration::from_millis(900));
                let c = snap(); diff("cand", &last, &c); send(h, DUMP, 0, 0);
                shot(&format!("{n}-{:x}-{mode}", p.langid));
                if mode == "resend" { // 候选窗显示着时再发一次，密集采样看有没有闪
                    let mut last = c.clone();
                    for _ in 0..3 { send(ime, WM_IME_SETCONTEXT, 1, 0x0F); place(ime, px, py, 3);
                        for _ in 0..25 { let n = snap(); for h in last.keys() { if !n.contains_key(h) { println!("  key gone {h:x}"); } } diff("key", &last, &n); last = n; sleep(Duration::from_millis(4)); } }
                }
                for (h, x) in snap() { if !a.contains_key(&h) { println!("  final {h:x} {x:?}"); } }
                key(VK_ESCAPE.0, false); key(VK_ESCAPE.0, false);
                let _ = child.kill(); let _ = child.wait(); sleep(Duration::from_millis(300));
            }
        }
    }
}
fn main() {
    unsafe { let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2); }
    if std::env::args().nth(1).as_deref() == Some("game") { game() } else { drive() }
}
