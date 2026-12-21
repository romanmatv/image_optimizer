//! Системные диалоги выбора файлов и папок.

use image_optimizer::core::decode::INPUT_EXTENSIONS;
use image_optimizer::i18n::tr;
use std::path::PathBuf;
use windows::Win32::Foundation::HWND;
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
    CoTaskMemFree, CoUninitialize,
};
use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
use windows::Win32::UI::Shell::{
    FOS_ALLOWMULTISELECT, FOS_FORCEFILESYSTEM, FOS_PICKFOLDERS, FileOpenDialog, IFileOpenDialog,
    SIGDN_FILESYSPATH,
};
use windows::core::{HSTRING, PCWSTR};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pick {
    Files,
    Folders,
    OutputFolder,
}

/// Показывает диалог в отдельном потоке, чтобы интерфейс продолжал обновляться.
///
/// Пустой список — пользователь отменил выбор.
pub fn open(pick: Pick, owner: isize, done: impl FnOnce(Vec<PathBuf>) + Send + 'static) {
    std::thread::spawn(move || {
        // SAFETY: COM инициализируется и освобождается в этом же потоке; все интерфейсы
        // уничтожаются внутри show до CoUninitialize.
        let paths = unsafe {
            let initialized = CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_ok();
            let paths = show(pick, HWND(owner as *mut _)).unwrap_or_default();
            if initialized {
                CoUninitialize();
            }
            paths
        };
        done(paths);
    });
}

unsafe fn show(pick: Pick, owner: HWND) -> windows::core::Result<Vec<PathBuf>> {
    let patterns: Vec<String> = INPUT_EXTENSIONS.iter().map(|e| format!("*.{e}")).collect();
    let patterns = HSTRING::from(patterns.join(";"));
    let name = HSTRING::from(tr().dialog_filter);
    let filter = [COMDLG_FILTERSPEC {
        pszName: PCWSTR(name.as_ptr()),
        pszSpec: PCWSTR(patterns.as_ptr()),
    }];
    unsafe {
        let dialog: IFileOpenDialog =
            CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER)?;
        let mut options = dialog.GetOptions()? | FOS_FORCEFILESYSTEM;
        match pick {
            Pick::Files => {
                options |= FOS_ALLOWMULTISELECT;
                dialog.SetFileTypes(&filter)?;
                dialog.SetTitle(&HSTRING::from(tr().dialog_files))?;
            }
            Pick::Folders => {
                options |= FOS_PICKFOLDERS | FOS_ALLOWMULTISELECT;
                dialog.SetTitle(&HSTRING::from(tr().dialog_folders))?;
            }
            Pick::OutputFolder => {
                options |= FOS_PICKFOLDERS;
                dialog.SetTitle(&HSTRING::from(tr().dialog_output))?;
            }
        }
        dialog.SetOptions(options)?;
        dialog.Show(Some(owner))?;
        let results = dialog.GetResults()?;
        (0..results.GetCount()?)
            .map(|index| {
                let name = results
                    .GetItemAt(index)?
                    .GetDisplayName(SIGDN_FILESYSPATH)?;
                let path = PathBuf::from(HSTRING::from_wide(name.as_wide()).to_os_string());
                CoTaskMemFree(Some(name.0.cast()));
                Ok(path)
            })
            .collect()
    }
}
