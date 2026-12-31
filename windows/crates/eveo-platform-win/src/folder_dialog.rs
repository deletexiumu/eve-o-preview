// SPDX-License-Identifier: GPL-3.0-or-later
//
// 选择文件夹的系统窗口（IFileOpenDialog 加 FOS_PICKFOLDERS），「配置文件」一节用它选新的位置
// （docs/design-config-location.md 第 3 节）。
// 窗口在自己的线程上弹出：Show 要等用户选完才返回，放在主线程上时缩略图、热键与写盘都会停住。
// 结果经通道交回，主线程在定时器里取。所有者窗口在主线程上，系统会在选择期间禁用它，窗口也不会落到它后面。

//! 选择文件夹。

use std::io;
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::thread;

use windows::Win32::Foundation::HWND;
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoCreateInstance, CoInitializeEx,
    CoTaskMemFree, CoUninitialize,
};
use windows::Win32::UI::Shell::{
    FOS_FORCEFILESYSTEM, FOS_PATHMUSTEXIST, FOS_PICKFOLDERS, FileOpenDialog, IFileOpenDialog,
    SIGDN_FILESYSPATH,
};
use windows::core::{HSTRING, Result};

/// 一个开着的选择窗口。
#[derive(Debug)]
pub struct FolderDialog {
    /// 选完后送来结果：选中的文件夹，取消时为 `None`。
    result: Receiver<Option<PathBuf>>,
}

impl FolderDialog {
    /// 弹出选择窗口。`owner` 是所有者窗口，`title` 是窗口标题。线程建不出来时返回错误。
    pub fn open(owner: Option<HWND>, title: &str) -> io::Result<Self> {
        let (sender, result) = mpsc::channel();
        // 句柄只是一个数，换成整数才能交给别的线程；在那边只当所有者传给系统，不直接操作。
        let owner = owner.map(|hwnd| hwnd.0 as isize);
        let title = title.to_owned();
        thread::Builder::new()
            .name("folder-dialog".into())
            .spawn(move || {
                let chosen = pick(owner.map(|raw| HWND(raw as *mut _)), &title);
                // 主线程已经退出时没有人收，忽略。
                let _ = sender.send(chosen);
            })?;
        Ok(Self { result })
    }

    /// 取结果：还开着时为 `None`；选中时内层是文件夹，取消或失败时内层为 `None`。
    pub fn poll(&self) -> Option<Option<PathBuf>> {
        match self.result.try_recv() {
            Ok(chosen) => Some(chosen),
            Err(TryRecvError::Empty) => None,
            // 线程没送结果就没了：按取消处理，按钮恢复可用。
            Err(TryRecvError::Disconnected) => Some(None),
        }
    }
}

/// 在本线程上弹出窗口，等用户选完。
fn pick(owner: Option<HWND>, title: &str) -> Option<PathBuf> {
    // SAFETY: 本线程刚建，还没有初始化过 COM；成功后在下面配对释放。系统的文件窗口要求单线程套间。
    let initialized = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) };
    if initialized.is_err() {
        return None;
    }
    // 用户取消时 Show 返回错误码 ERROR_CANCELLED，与真的失败一样按没有选处理。
    let chosen = show(owner, title).ok();
    // SAFETY: 与上面成功的 CoInitializeEx 配对；COM 对象都在 show 返回前释放了。
    unsafe { CoUninitialize() };
    chosen
}

/// 建窗口、显示并取出选中的路径。
fn show(owner: Option<HWND>, title: &str) -> Result<PathBuf> {
    // SAFETY: 本线程已初始化 COM；接口指针由 windows crate 管理引用计数，返回时自动释放。
    // GetDisplayName 返回的字符串由系统分配，读完后用 CoTaskMemFree 释放一次。
    unsafe {
        let dialog: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER)?;
        // 只要真实的文件夹：「此电脑」、库之类没有路径的位置选不了。
        let options = dialog.GetOptions()?;
        dialog.SetOptions(options | FOS_PICKFOLDERS | FOS_FORCEFILESYSTEM | FOS_PATHMUSTEXIST)?;
        dialog.SetTitle(&HSTRING::from(title))?;
        dialog.Show(owner)?;
        let raw = dialog.GetResult()?.GetDisplayName(SIGDN_FILESYSPATH)?;
        let path = raw.to_string();
        CoTaskMemFree(Some(raw.0 as *const _));
        Ok(PathBuf::from(path?))
    }
}
